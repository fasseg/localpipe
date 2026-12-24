//! Step 1: a square picture of a surface whose edges fit together.

use iced::widget::text_editor;
use lp_core::{Job, JobSpec, ParamValue};

use super::Blocked;
use super::item::Item;
use crate::state::create::{Measured, Source, random_seed, title};

/// Textures to choose from.
pub const MAX_TEXTURES: u32 = 4;
const SIDE: i64 = 1024;
const WORDS: &str = "text_to_texture";
const PAINT: &str = "photo_to_texture";
const REPAIR: &str = "repair_texture";

/// Where the texture comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum From {
    #[default]
    Words,
    Photo,
}

/// What happens to a photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Way {
    /// Straightens it and removes shadows and things that do not belong.
    #[default]
    Paint,
    /// Keeps it and only makes its edges fit.
    Repair,
}

/// What the surface belongs to, which decides about the description and sensible sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Ground,
    Wall,
    Wood,
    Metal,
    Fabric,
    Rock,
}

impl Kind {
    pub const ALL: [Self; 6] =
        [Self::Ground, Self::Wall, Self::Wood, Self::Metal, Self::Fabric, Self::Rock];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ground => "Ground",
            Self::Wall => "Wall",
            Self::Wood => "Wood",
            Self::Metal => "Metal",
            Self::Fabric => "Fabric",
            Self::Rock => "Rock",
        }
    }

    /// The word in the job, in the place of a preset.
    fn id(self) -> &'static str {
        match self {
            Self::Ground => "texture-ground",
            Self::Wall => "texture-wall",
            Self::Wood => "texture-wood",
            Self::Metal => "texture-metal",
            Self::Fabric => "texture-fabric",
            Self::Rock => "texture-rock",
        }
    }

    /// The kind that the user chose. Jobs further down the way carry it along.
    pub fn of_job(job: &Job) -> Self {
        let id = job.spec.preset.as_deref();
        Self::ALL.into_iter().find(|kind| Some(kind.id()) == id).unwrap_or_default()
    }

    /// Metres that a texture of about one megapixel usually shows.
    pub fn usual_size(self) -> &'static str {
        match self {
            Self::Ground | Self::Wall | Self::Rock => "2",
            Self::Wood | Self::Metal => "1",
            Self::Fabric => "0.5",
        }
    }

    /// The words that worked best, around those of the user.
    fn describe(self, words: &str) -> String {
        let (detail, from) = match self {
            Self::Ground => ("", "above"),
            Self::Wall => ("", "the front"),
            Self::Wood => (", natural wood grain", "above"),
            Self::Metal => (", metal surface", "above"),
            Self::Fabric => (", flat fabric with a visible weave", "above"),
            Self::Rock => (", natural stone surface", "above"),
        };
        format!(
            "Material texture of {words}{detail}, scanned straight from {from}, flat orthographic \
             view, the surface fills the whole frame, even diffuse light without shadows or \
             highlights, sharp fine detail"
        )
    }
}

fn repaint(words: &str) -> String {
    format!(
        "Turn the surface in this picture into a seamless material texture of {words}, seen \
         straight from the front, flat orthographic view, only the same material spread evenly \
         over the whole frame, no other objects, even diffuse light without shadows"
    )
}

#[derive(Debug, Clone)]
pub enum Message {
    From(From),
    Kind(Kind),
    Words(text_editor::Action),
    /// Replaces the words.
    Example(&'static str),
    Way(Way),
    /// Makes room for another photo.
    NoPhoto,
    Sideways(bool),
    Images(u32),
}

pub struct Texture {
    pub from: From,
    pub kind: Kind,
    pub words: text_editor::Content,
    pub way: Way,
    pub photo: Option<Source>,
    /// Repeats only to the left and right, for walls with a top and a bottom.
    pub sideways: bool,
    pub images: u32,
}

impl Default for Texture {
    fn default() -> Self {
        Self {
            from: From::default(),
            kind: Kind::default(),
            words: text_editor::Content::new(),
            way: Way::default(),
            photo: None,
            sideways: false,
            images: MAX_TEXTURES,
        }
    }
}

impl Texture {
    pub fn update(&mut self, message: Message) {
        match message {
            Message::From(from) => self.from = from,
            Message::Kind(kind) => self.kind = kind,
            Message::Words(action) => self.words.perform(action),
            Message::Example(words) => self.set_words(words),
            Message::Way(way) => self.way = way,
            Message::NoPhoto => self.photo = None,
            Message::Sideways(sideways) => self.sideways = sideways,
            Message::Images(images) => self.images = images.clamp(1, MAX_TEXTURES),
        }
    }

    pub fn set_words(&mut self, words: &str) {
        self.words = text_editor::Content::with_text(words);
    }

    pub fn text(&self) -> String {
        self.words.text().trim().trim_end_matches(['.', ',']).to_owned()
    }

    pub fn workflow(&self) -> &'static str {
        match (self.from, self.way) {
            (From::Words, _) => WORDS,
            (From::Photo, Way::Paint) => PAINT,
            (From::Photo, Way::Repair) => REPAIR,
        }
    }

    /// Why no texture can be made, apart from missing models.
    pub fn blocked(&self) -> Option<Blocked> {
        if self.from == From::Photo {
            match self.photo.as_ref().map(|photo| photo.size) {
                None => return Some(Blocked::NoPhoto),
                Some(Measured::Pending) => return Some(Blocked::Opening),
                Some(Measured::Failed) => return Some(Blocked::PhotoMissing),
                Some(Measured::Known(..)) => {}
            }
        }
        self.text().is_empty().then_some(Blocked::NoWords)
    }

    pub fn specs(&self) -> Vec<JobSpec> {
        let words = self.text();
        let prompt = match (self.from, self.way) {
            (From::Words, _) => self.kind.describe(&words),
            (From::Photo, Way::Paint) => repaint(&words),
            (From::Photo, Way::Repair) => words.clone(),
        };
        let mut params: std::collections::BTreeMap<String, ParamValue> = [
            ("prompt", ParamValue::Text(prompt)),
            ("tile_x", ParamValue::Bool(true)),
            ("tile_y", ParamValue::Bool(!self.sideways)),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .into();
        if self.workflow() != REPAIR {
            params.insert("width".into(), ParamValue::Int(SIDE));
            params.insert("height".into(), ParamValue::Int(SIDE));
        }
        if let Some(photo) = self.photo.as_ref().filter(|_| self.from == From::Photo) {
            params.insert("image".into(), ParamValue::Text(photo.path.clone()));
        }
        let first = random_seed();
        let spec = |index: u32| {
            let mut params = params.clone();
            params.insert("seed".into(), ParamValue::Int(first.wrapping_add(index.into())));
            JobSpec {
                workflow: self.workflow().into(),
                title: title(&words),
                params,
                loras: Vec::new(),
                low_memory: false,
                written_prompt: Some(words.clone()),
                preset: Some(self.kind.id().into()),
                agent: None,
                training: None,
            }
        };
        (0..self.images).map(spec).collect()
    }

    pub fn measured(&mut self, path: &str, size: Option<(u32, u32)>) {
        if let Some(photo) = self.photo.as_mut().filter(|photo| photo.path == path) {
            photo.size = size.map_or(Measured::Failed, |(w, h)| Measured::Known(w, h));
        }
    }

    /// Fills the form with what led to this texture.
    pub fn reuse(&mut self, job: &Job) {
        let Some(item) = Item::of(job) else { return };
        self.kind = Kind::of_job(job);
        self.set_words(job.spec.written_prompt.as_deref().unwrap_or(&job.spec.title));
        self.sideways = item.is_sideways();
        self.from = if job.spec.workflow == WORDS { From::Words } else { From::Photo };
        if self.from == From::Photo {
            self.way = if job.spec.workflow == REPAIR { Way::Repair } else { Way::Paint };
        }
        self.photo = item
            .text("image")
            .map(|path| Source { path: path.to_owned(), size: Measured::Pending });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kind_and_the_way_shape_the_words() {
        let mut form = Texture::default();
        form.update(Message::Example("old red bricks."));
        form.update(Message::Kind(Kind::Wall));
        form.update(Message::Images(2));
        let specs = form.specs();
        let prompt = |spec: &JobSpec| match &spec.params["prompt"] {
            ParamValue::Text(text) => text.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(specs.len(), 2);
        assert_ne!(specs[0].params["seed"], specs[1].params["seed"]);
        let start = "Material texture of old red bricks, scanned straight from the front, flat";
        assert!(prompt(&specs[0]).starts_with(start), "{}", prompt(&specs[0]));

        form.update(Message::From(From::Photo));
        assert_eq!(form.blocked(), Some(Blocked::NoPhoto));
        form.photo = Some(Source { path: "inputs/a.png".into(), size: Measured::Known(900, 700) });
        assert_eq!(form.blocked(), None);
        assert!(prompt(&form.specs()[0]).starts_with("Turn the surface in this picture into"));
        form.update(Message::Way(Way::Repair));
        form.update(Message::Sideways(true));
        let repair = form.specs().remove(0);
        assert_eq!(prompt(&repair), "old red bricks");
        assert_eq!(repair.params["tile_y"], ParamValue::Bool(false));
        assert!(!repair.params.contains_key("width"), "the workflow has no such setting");
    }
}
