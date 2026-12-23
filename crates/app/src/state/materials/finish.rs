//! Step 3: what no picture can tell, such as the real size of the surface.

use std::collections::BTreeMap;

use lp_core::material::{BASE_COLOR, HEIGHT, Look, Metal, NORMAL, OCCLUSION, ROUGHNESS, output};
use lp_core::{Job, ParamValue};

use super::item::Item;
use super::texture::Kind;
use crate::state::number::{self, NAME_LENGTH};

/// In metres.
const SIZES: std::ops::RangeInclusive<f64> = 0.01..=100.0;
pub const USUAL_SIZES: [&str; 4] = ["0.5", "1", "2", "4"];
/// In percent.
pub const RELIEF: std::ops::RangeInclusive<i32> = 0..=200;
pub const GLOSS: std::ops::RangeInclusive<i32> = -100..=100;

#[derive(Debug, Clone)]
pub enum Message {
    Name(String),
    Size(String),
    /// The size is typed completely, so that the viewer can show it.
    ShowSize,
    /// One of the usual sizes.
    UsualSize(&'static str),
    Relief(i32),
    Gloss(i32),
    Metal(Metal),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finish {
    pub name: String,
    /// Metres that the texture covers before it repeats, as it was typed.
    pub size: String,
    /// The last complete size, which the viewer shows. Every change means loading again.
    pub shown: f64,
    /// In percent.
    pub relief: i32,
    pub gloss: i32,
    pub metal: Metal,
}

impl Finish {
    pub fn usual(kind: Kind, title: &str) -> Self {
        let metal = if kind == Kind::Metal { Metal::GreyParts } else { Metal::None };
        Self {
            name: number::name(title),
            size: kind.usual_size().into(),
            shown: number::parse(kind.usual_size(), SIZES).unwrap_or(1.0),
            relief: 100,
            gloss: 0,
            metal,
        }
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Name(text) => self.name = number::name(&text),
            Message::Size(text) => self.size = number::typed(&text),
            Message::ShowSize => self.shown = self.metres().unwrap_or(self.shown),
            Message::UsualSize(text) => {
                self.size = text.into();
                self.update(Message::ShowSize);
            }
            Message::Relief(percent) => self.relief = percent.clamp(*RELIEF.start(), *RELIEF.end()),
            Message::Gloss(percent) => self.gloss = percent.clamp(*GLOSS.start(), *GLOSS.end()),
            Message::Metal(metal) => self.metal = metal,
        }
    }

    pub fn file_name(&self) -> String {
        number::file(&self.name, "material")
    }

    /// `None` if it is no sensible size.
    pub fn metres(&self) -> Option<f64> {
        number::parse(&self.size, SIZES)
    }

    pub fn look(&self) -> Look {
        Look {
            relief: self.relief as f32 / 100.0,
            gloss: self.gloss as f32 / 100.0,
            metal: self.metal,
        }
    }

    pub fn metal_text(&self) -> &'static str {
        match self.metal {
            Metal::None => "no metal",
            Metal::All => "metal",
            Metal::GreyParts => "grey parts are metal",
        }
    }

    /// `None` if the size cannot be used or a map is missing.
    pub fn params(&self, maps: &Job) -> Option<BTreeMap<String, ParamValue>> {
        let share = |percent: i32| ParamValue::Float(f64::from(percent) / 100.0);
        let mut params: BTreeMap<String, ParamValue> = [
            ("name", ParamValue::Text(self.file_name())),
            ("size", ParamValue::Float(self.metres()?)),
            ("relief", share(self.relief)),
            ("gloss", share(self.gloss)),
            ("metal", ParamValue::Text(self.metal.id().into())),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .into();
        for name in [BASE_COLOR, NORMAL, HEIGHT, ROUGHNESS, OCCLUSION] {
            let file = output(maps, name)?.to_string_lossy().into_owned();
            params.insert(name.into(), ParamValue::Text(file));
        }
        Some(params)
    }

    /// The settings that `job` was made with.
    pub fn from_job(job: &Job) -> Self {
        let usual = Self::usual(Kind::of_job(job), &job.spec.title);
        let Some(item) = Item::of(job) else { return usual };
        let percent =
            |name, usual| item.number(name).map_or(usual, |share| (share * 100.0).round() as i32);
        let metal = Metal::ALL.into_iter().find(|metal| Some(metal.id()) == item.text("metal"));
        let limit = |text: String| text.chars().take(NAME_LENGTH).collect();
        Self {
            name: limit(usual.name),
            size: item.number("size").map_or(usual.size, |size| size.to_string()),
            shown: item.number("size").unwrap_or(usual.shown),
            relief: percent("relief", usual.relief),
            gloss: percent("gloss", usual.gloss),
            metal: metal.unwrap_or(usual.metal),
        }
    }
}
