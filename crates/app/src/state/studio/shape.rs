//! Step 3: how the 3D model is made.

use std::collections::BTreeMap;

use lp_core::{Job, ParamValue};

use super::asset::Asset;
use crate::state::create::random_seed;

/// Triangle limits on the slider.
pub const FACES: [u32; 10] =
    [5_000, 10_000, 20_000, 30_000, 50_000, 75_000, 100_000, 150_000, 200_000, 300_000];
pub const TEXTURES: [u32; 3] = [1024, 2048, 4096];
const MAX_SEED_DIGITS: usize = 18;

/// The model that turns a picture into a 3D object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sculptor {
    #[default]
    Trellis,
    /// Follows the picture more closely, but guesses worse at what the picture does not show.
    Pixal,
}

impl Sculptor {
    pub const ALL: [Self; 2] = [Self::Trellis, Self::Pixal];

    pub fn of(job: &Job) -> Self {
        let is_own = |own: &Self| {
            Quality::ALL.iter().any(|quality| quality.workflow(*own) == job.spec.workflow)
        };
        Self::ALL.into_iter().find(is_own).unwrap_or_default()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Trellis => "TRELLIS.2",
            Self::Pixal => "Pixal3D",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Draft,
    Standard,
    Fine,
}

/// What the engine needs to know about a quality, and the usual settings for it.
struct Recipe {
    resolution: Option<u32>,
    remesh: u32,
    faces: u32,
    texture: u32,
}

impl Quality {
    pub const ALL: [Self; 3] = [Self::Draft, Self::Standard, Self::Fine];

    fn recipe(self) -> Recipe {
        let (resolution, remesh, faces, texture) = match self {
            Self::Draft => (None, 512, 20_000, 1024),
            Self::Standard => (Some(1024), 768, 50_000, 2048),
            Self::Fine => (Some(1536), 1024, 100_000, 4096),
        };
        Recipe { resolution, remesh, faces, texture }
    }

    pub fn of(job: &Job) -> Self {
        let resolution = match job.spec.params.get("resolution") {
            Some(ParamValue::Int(value)) => *value,
            _ => 1024,
        };
        match job.spec.workflow.as_str() {
            "image_to_3d_draft" | "image_to_3d_pixal_draft" => Self::Draft,
            _ if resolution > 1024 => Self::Fine,
            _ => Self::Standard,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Standard => "Standard",
            Self::Fine => "Fine",
        }
    }

    /// Measured on an RX 7800 XT. It depends on how much surface the object has.
    pub fn time(self, sculptor: Sculptor) -> &'static str {
        match (sculptor, self) {
            (Sculptor::Trellis, Self::Draft) => "about 30 seconds",
            (Sculptor::Trellis, Self::Standard) => "1 to 5 minutes",
            (Sculptor::Trellis, Self::Fine) => "3 to 25 minutes",
            (Sculptor::Pixal, Self::Draft) => "about 40 seconds",
            (Sculptor::Pixal, Self::Standard) => "1 to 4 minutes",
            (Sculptor::Pixal, Self::Fine) => "2 to 15 minutes",
        }
    }

    pub fn workflow(self, sculptor: Sculptor) -> &'static str {
        match (sculptor, self) {
            (Sculptor::Trellis, Self::Draft) => "image_to_3d_draft",
            (Sculptor::Trellis, _) => "image_to_3d",
            (Sculptor::Pixal, Self::Draft) => "image_to_3d_pixal_draft",
            (Sculptor::Pixal, _) => "image_to_3d_pixal",
        }
    }
}

/// One of the three random decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seed {
    /// Where there is something at all.
    Structure,
    Surface,
    Texture,
}

impl Seed {
    pub const ALL: [Self; 3] = [Self::Structure, Self::Surface, Self::Texture];

    fn param(self) -> &'static str {
        match self {
            Self::Structure => "structure_seed",
            Self::Surface => "shape_seed",
            Self::Texture => "texture_seed",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Sculptor(Sculptor),
    Quality(Quality),
    Faces(u32),
    Texture(u32),
    Seed(Seed, String),
    Roll(Seed),
    ToggleAdvanced,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub sculptor: Sculptor,
    pub quality: Quality,
    pub faces: u32,
    pub texture: u32,
    pub seeds: [String; 3],
    pub advanced: bool,
}

impl Default for Shape {
    fn default() -> Self {
        let Recipe { faces, texture, .. } = Quality::Draft.recipe();
        let seeds = [(); 3].map(|()| random_seed().to_string());
        let sculptor = Sculptor::default();
        Self { sculptor, quality: Quality::Draft, faces, texture, seeds, advanced: false }
    }
}

impl Shape {
    pub fn update(&mut self, message: Message) {
        match message {
            Message::Sculptor(sculptor) => self.sculptor = sculptor,
            Message::Quality(quality) => self.set_quality(quality),
            Message::Faces(faces) => {
                self.faces = faces.clamp(FACES[0], FACES[FACES.len() - 1]);
            }
            Message::Texture(size) => self.texture = size,
            Message::Seed(which, text) => {
                self.seeds[which as usize] =
                    text.chars().filter(char::is_ascii_digit).take(MAX_SEED_DIGITS).collect();
            }
            Message::Roll(which) => self.roll(which),
            Message::ToggleAdvanced => self.advanced = !self.advanced,
        }
    }

    /// Values that the user has changed stay.
    pub fn set_quality(&mut self, quality: Quality) {
        let (old, new) = (self.quality.recipe(), quality.recipe());
        if self.faces == old.faces {
            self.faces = new.faces;
        }
        if self.texture == old.texture {
            self.texture = new.texture;
        }
        self.quality = quality;
    }

    pub fn workflow(&self) -> &'static str {
        self.quality.workflow(self.sculptor)
    }

    pub fn seed(&self, which: Seed) -> &str {
        &self.seeds[which as usize]
    }

    pub fn roll(&mut self, which: Seed) {
        self.seeds[which as usize] = random_seed().to_string();
    }

    /// `None` if a seed is missing.
    pub fn params(&self, image: &str) -> Option<BTreeMap<String, ParamValue>> {
        let recipe = self.quality.recipe();
        let mut params: BTreeMap<String, ParamValue> = [
            ("faces", self.faces),
            ("texture_size", self.texture),
            ("atlas_size", self.texture),
            ("normal_size", self.texture),
            ("remesh_resolution", recipe.remesh),
        ]
        .into_iter()
        .chain(recipe.resolution.map(|resolution| ("resolution", resolution)))
        .map(|(name, value)| (name.to_owned(), ParamValue::Int(value.into())))
        .collect();
        for which in Seed::ALL {
            let seed = self.seed(which).parse().ok()?;
            params.insert(which.param().into(), ParamValue::Int(seed));
        }
        params.insert("image".into(), ParamValue::Text(image.into()));
        Some(params)
    }

    /// The settings that `job` was made with.
    pub fn from_job(job: &Job) -> Self {
        let quality = Quality::of(job);
        let recipe = quality.recipe();
        let whole = |name| Asset::of(job).and_then(|asset| asset.whole(name));
        let size = |name, usual| whole(name).and_then(|v| u32::try_from(v).ok()).unwrap_or(usual);
        Self {
            sculptor: Sculptor::of(job),
            quality,
            faces: size("faces", recipe.faces),
            texture: size("texture_size", recipe.texture),
            seeds: Seed::ALL.map(|which| whole(which.param()).unwrap_or(0).to_string()),
            advanced: false,
        }
    }
}
