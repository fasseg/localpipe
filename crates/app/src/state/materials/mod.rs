//! The Materials page: from words or a photo to a material in a game engine, and building pieces
//! that are covered with it.
//!
//! As on the 3D page, what is on the page is found again in the jobs, because each one names the
//! files it was made from.

pub mod finish;
mod flow;
pub mod item;
pub mod kit;
mod pieces;
mod query;
pub mod texture;

use std::collections::BTreeMap;
use std::path::PathBuf;

use lp_core::{Job, JobId, ParamValue, material};
use lp_viewport::{Body, Camera, Side, View};

use super::create::Source;
use super::made::file_of;
use super::studio::models::Models;
use finish::Finish;
use item::Surface;
use kit::Kit;
pub use query::Blocked;
use texture::{Kind, Texture};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Material,
    Pieces,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Step {
    #[default]
    Texture,
    Maps,
    Finish,
    Export,
}

impl Step {
    pub const ALL: [Self; 4] = [Self::Texture, Self::Maps, Self::Finish, Self::Export];
}

/// How large the maps are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Detail {
    /// As large as the texture.
    #[default]
    Single,
    /// Twice as large, with new fine detail.
    Double,
}

impl Detail {
    pub const ALL: [Self; 2] = [Self::Single, Self::Double];

    pub fn workflow(self) -> &'static str {
        material::MAPS[self as usize]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Single => "1K",
            Self::Double => "2K",
        }
    }

    /// `None` if the texture has no file.
    pub fn params(self, texture: &Job) -> Option<BTreeMap<String, ParamValue>> {
        // The larger maps are painted again a little, with the words of the texture.
        let carried: &[&str] = match self {
            Self::Single => &["tile_x", "tile_y"],
            Self::Double => &["tile_x", "tile_y", "prompt", "seed"],
        };
        let file = file_of(texture)?.to_string_lossy().into_owned();
        let known =
            |name: &&str| Some(((*name).to_owned(), texture.spec.params.get(*name)?.clone()));
        let image = ("image".to_owned(), ParamValue::Text(file));
        Some(carried.iter().filter_map(known).chain([image]).collect())
    }

    /// Measured on an RX 7800 XT.
    pub fn time(self) -> &'static str {
        match self {
            Self::Single => "About 30 seconds",
            Self::Double => "About 3 minutes",
        }
    }
}

/// One picture of a material on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Map {
    Colour,
    Relief,
    Height,
    Roughness,
    Gaps,
}

impl Map {
    fn file(self) -> &'static str {
        match self {
            Self::Colour => material::BASE_COLOR,
            Self::Relief => material::NORMAL,
            Self::Height => material::HEIGHT,
            Self::Roughness => material::ROUGHNESS,
            Self::Gaps => material::OCCLUSION,
        }
    }
}

/// What the viewer shows and what it is loaded from.
#[derive(Debug, Clone, PartialEq)]
pub enum Solid {
    /// A material and how many metres it covers before it repeats.
    Surface(Surface, f32),
    Pieces(PathBuf),
}

#[derive(Debug, Clone)]
pub enum Message {
    Tab(Tab),
    /// Unfolds a step.
    Show(Step),
    /// Clears the page for another material, or another set of pieces.
    New,
    /// Puts the result of a job on the page, with everything that led to it.
    Open(JobId),
    /// The main button of the open step.
    Next,
    /// Hides a failed job and shows what was there before.
    Dismiss(JobId),

    Texture(texture::Message),
    PickFile,
    ImportPath,
    Import(PathBuf),
    Imported(Result<Source, String>),
    /// Starts from the picture of an earlier job.
    TakePicture(JobId),
    CancelTextures,
    /// Continues with this texture.
    Pick(JobId),
    Detail(Detail),
    /// Makes small maps after large ones needed too much memory.
    SmallerMaps(JobId),
    Finish(finish::Message),

    ShowKit(kit::Step),
    Kit(kit::Message),
    Cover(kit::Part, Option<JobId>),
    /// Shows every piece instead of the sample building.
    Apart(bool),

    /// Shows one map alone, or the whole material.
    Alone(Option<Map>),
    Repeated(bool),
    Body(Body),
    Camera(Camera),
    From3d(Side),
    Fit,
    View(View),
    Loaded(Solid, Result<lp_viewport::Model, String>),
    /// Tries again to load what is on the stage.
    Reload,
}

/// How a 3D model is looked at.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Looking {
    pub camera: Camera,
    pub view: View,
}

/// Which jobs the page waits for.
#[derive(Debug, Clone, Copy)]
struct Waiting<S> {
    /// Shows new results as soon as they are finished, until the user looks at something else.
    follow: bool,
    /// A job was sent for this step, but the backend has not confirmed it yet.
    starting: Option<S>,
    dismissed: Option<JobId>,
}

impl<S> Default for Waiting<S> {
    fn default() -> Self {
        Self { follow: true, starting: None, dismissed: None }
    }
}

#[derive(Default)]
pub struct Materials {
    pub tab: Tab,

    pub step: Step,
    /// The description in the first step.
    pub form: Texture,
    pub importing: bool,
    /// The newest textures belong together with this one.
    batch: Option<JobId>,
    pub title: String,
    prompt: Option<String>,
    kind: Kind,
    pub texture: Option<JobId>,
    pub detail: Detail,
    /// The versions that the later steps work with.
    pub maps: Option<JobId>,
    pub finish: Finish,
    pub material: Option<JobId>,
    waiting: Waiting<Step>,
    pub looking: Looking,

    pub kit_step: kit::Step,
    pub kit: Kit,
    pub built: Option<JobId>,
    pub apart: bool,
    kit_waiting: Waiting<kit::Step>,
    pub kit_looking: Looking,

    /// Shows flat pictures several times next to each other.
    pub once: bool,
    pub alone: Option<Map>,
    pub solids: Models<Solid>,
    /// Stays on the stage while the next version is loading.
    last_drawn: Option<Solid>,
}

impl Default for Finish {
    fn default() -> Self {
        Self::usual(Kind::default(), "")
    }
}

impl Materials {
    /// The job whose result can be exported now.
    pub fn exportable(&self) -> Option<JobId> {
        match self.tab {
            Tab::Material => self.material,
            Tab::Pieces => self.built,
        }
    }

    /// The camera and light of what is on the stage.
    pub fn seen(&self) -> &Looking {
        match self.tab {
            Tab::Material => &self.looking,
            Tab::Pieces => &self.kit_looking,
        }
    }

    fn seen_mut(&mut self) -> &mut Looking {
        match self.tab {
            Tab::Material => &mut self.looking,
            Tab::Pieces => &mut self.kit_looking,
        }
    }

    /// The body that a material is shown on.
    pub fn body(&self) -> Body {
        let level = self.looking.view.level;
        Body::ALL.into_iter().find(|body| body.level() == level).unwrap_or_default()
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Forgets the material, but not how the user likes to work.
    fn clear(&mut self) {
        self.form = Texture { images: self.form.images, ..Texture::default() };
        (self.batch, self.texture, self.maps, self.material) = (None, None, None, None);
        (self.title, self.prompt, self.kind) = (String::new(), None, Kind::default());
        self.importing = false;
        self.finish = Finish::default();
        self.waiting = Waiting::default();
        self.looking.camera = Camera::at_body(self.body());
        (self.alone, self.last_drawn) = (None, None);
    }

    fn clear_kit(&mut self) {
        self.kit = Kit::default();
        (self.built, self.apart) = (None, false);
        self.kit_waiting = Waiting::default();
        self.kit_looking.camera = Camera::default();
        self.last_drawn = None;
    }
}
