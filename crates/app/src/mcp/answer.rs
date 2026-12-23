//! What agents get back.

use std::path::{Path, PathBuf};

use lp_core::{Job, JobId};
use rmcp::model::{CallToolResult, ContentBlock, PromptMessage, Role};
use serde::Serialize;
use serde_json::Value;

use crate::effects;
use crate::format;
use crate::state::made::{Made, What, file_of, what};
use crate::state::materials::item::{Item, Kind};
use crate::state::studio::asset::Asset;

/// A JPEG with a few words about what it shows.
#[derive(Debug, Clone)]
pub struct Shown {
    pub label: String,
    pub jpeg: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct Answer {
    pub data: Value,
    /// The same as text, with what matters most at the beginning.
    pub text: String,
    pub pictures: Vec<Shown>,
    pub is_error: bool,
}

impl Answer {
    pub fn new(data: &impl Serialize) -> Self {
        let text = serde_json::to_string(data).expect("answers have only text as keys");
        let data = serde_json::from_str(&text).expect("this was just written");
        Self { data, text, ..Self::default() }
    }
}

impl From<Answer> for CallToolResult {
    fn from(answer: Answer) -> Self {
        // Some clients show only the text, others only the structured part.
        let mut content = vec![ContentBlock::text(answer.text)];
        for picture in answer.pictures {
            content.push(ContentBlock::text(picture.label));
            // Only messages encode the bytes themselves.
            let jpeg = &picture.jpeg;
            let message = PromptMessage::new_image(Role::Assistant, jpeg, "image/jpeg", None, None);
            content.push(message.content);
        }
        let mut result =
            if answer.is_error { Self::error(content) } else { Self::success(content) };
        result.structured_content = Some(answer.data);
        result
    }
}

/// A finished job, as agents see it.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub id: JobId,
    /// The words that the descriptions of the tools use.
    pub is: &'static str,
    pub title: String,
    pub settings: String,
    pub file: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made: Option<String>,
    /// Width, height and depth.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_metres: Option<[f64; 3]>,
    /// One number for each level of detail.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub triangles: Vec<usize>,
}

impl Entry {
    /// `None` for jobs without a result.
    pub fn of(job: &Job, library: &Path) -> Option<Self> {
        let item = Item::of(job);
        let settings = match (item, Asset::of(job)) {
            (Some(item), _) => item.summary(),
            (_, Some(asset)) => asset.summary(),
            _ => Made::of(job)?.summary(),
        };
        Some(Self {
            id: job.id,
            is: word(job)?,
            title: job.spec.title.clone(),
            // Written for people, who like narrow spaces between thousands.
            settings: settings.replace('\u{a0}', " "),
            file: library.join(file_of(job)?),
            made: None,
            size_metres: None,
            triangles: Vec::new(),
        })
    }

    /// Adds what only the file tells. Slow for 3D models.
    pub fn measured(mut self) -> Self {
        if matches!(self.is, "prepared_model" | "character")
            && let Ok(model) = effects::model::load(&self.file)
        {
            let levels = model.levels();
            let short = |metres: f32| (f64::from(metres) * 1000.0).round() / 1000.0;
            self.size_metres = levels.first().map(|level| level.size.map(short));
            self.triangles = levels.iter().map(|level| level.triangles).collect();
        }
        self
    }

    pub fn dated(mut self, job: &Job) -> Self {
        self.made = job.finished_at.map(format::date);
        self
    }
}

/// `None` for jobs that add nothing to the library.
pub fn word(job: &Job) -> Option<&'static str> {
    if let Some(item) = Item::of(job) {
        return Some(match item.kind {
            Kind::Texture => "texture",
            Kind::Maps => "maps",
            Kind::Material => "material",
            Kind::Pieces => "building_pieces",
        });
    }
    Some(match what(job)? {
        What::Picture => "picture",
        What::CutOut => "cut_out",
        What::Model => "model",
        What::Ready => "prepared_model",
        What::Rigged => "character",
    })
}
