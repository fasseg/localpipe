//! LoRAs and checkpoints that the user added, as opposed to the models in the catalogue.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddonKind {
    /// Adjusts an image model, for example to add a style or a character.
    Lora,
    /// A complete image model of the SDXL family.
    Checkpoint,
}

impl AddonKind {
    /// Folder below `models/`.
    pub fn folder(self) -> &'static str {
        match self {
            Self::Lora => "loras",
            Self::Checkpoint => "checkpoints",
        }
    }
}

/// The model architecture that a LoRA was trained for, or that a checkpoint belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Family {
    ZImage,
    /// Qwen-Image 2.0 and 2.1.
    QwenImage2,
    Flux3Klein,
    Sdxl,
    Pony,
    Illustrious,
    /// Anything else, under the name its source uses. Not usable in this app.
    Other(String),
}

/// How well a LoRA suits a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fit {
    No,
    /// Same architecture but trained on a different variant. Loads, but may look worse.
    Partly,
    Yes,
}

impl Family {
    pub const USABLE: [Self; 6] = [
        Self::ZImage,
        Self::QwenImage2,
        Self::Flux3Klein,
        Self::Sdxl,
        Self::Pony,
        Self::Illustrious,
    ];

    /// The names Civitai uses for `baseModel`. The first one is for display.
    pub fn names(&self) -> &[&str] {
        match self {
            Self::ZImage => &["Z-Image", "ZImageTurbo", "ZImageBase"],
            Self::QwenImage2 => &["Qwen-Image 2", "Qwen 2"],
            Self::Flux3Klein => &["FLUX.3 Klein", "Flux.3 Klein"],
            Self::Sdxl => &["SDXL", "SDXL 1.0", "SDXL Lightning", "SDXL Hyper", "SDXL Turbo"],
            Self::Pony => &["Pony"],
            Self::Illustrious => &["Illustrious", "NoobAI"],
            Self::Other(_) => &[],
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Other(name) => name,
            known => known.names()[0],
        }
    }

    pub fn is_sdxl(&self) -> bool {
        matches!(self, Self::Sdxl | Self::Pony | Self::Illustrious)
    }

    /// Whether a LoRA of this family works on a model of family `base`.
    pub fn fits(&self, base: &Self) -> Fit {
        if self == base {
            Fit::Yes
        } else if self.is_sdxl() && base.is_sdxl() {
            Fit::Partly
        } else {
            Fit::No
        }
    }
}

impl From<String> for Family {
    fn from(name: String) -> Self {
        Self::USABLE
            .into_iter()
            .find(|family| family.names().iter().any(|known| known.eq_ignore_ascii_case(&name)))
            .unwrap_or(Self::Other(name))
    }
}

impl From<Family> for String {
    fn from(family: Family) -> Self {
        family.name().to_owned()
    }
}

/// Where an add-on came from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AddonSource {
    /// Host name, for example `civitai.com`.
    pub host: String,
    pub model: u64,
    pub version: u64,
}

impl AddonSource {
    /// The page a person would open in a browser.
    pub fn page(&self) -> String {
        format!("https://{}/models/{}?modelVersionId={}", self.host, self.model, self.version)
    }
}

/// An installed LoRA or checkpoint. Identified by `kind` and `file`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Addon {
    pub kind: AddonKind,
    /// Relative to the kind's folder. The same text that [`LoraUse::file`](crate::LoraUse) uses.
    pub file: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    /// `None` if it could not be recognised. The user can set it.
    #[serde(default)]
    pub family: Option<Family>,
    pub size: u64,
    /// `None` until the file was read completely once. Lower case.
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub trigger_words: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Absolute path of a small picture.
    #[serde(default)]
    pub preview: Option<PathBuf>,
    #[serde(default)]
    pub source: Option<AddonSource>,
    /// Whether its author allows selling images made with it. `None` if unknown.
    #[serde(default)]
    pub sell_images: Option<bool>,
    #[serde(default)]
    pub favourite: bool,
    /// Strength to start with when a LoRA is added to an image.
    #[serde(default = "full")]
    pub strength: f32,
    /// Rated as adult content by its source.
    #[serde(default)]
    pub adult: bool,
    /// Belongs to a catalogue model. It is deleted there, not here.
    #[serde(default)]
    pub from_catalog: bool,
}

fn full() -> f32 {
    1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_understand_the_names_of_civitai_and_their_own() {
        for (name, family) in [
            ("ZImageTurbo", Family::ZImage),
            ("Qwen 2", Family::QwenImage2),
            ("Flux.3 Klein", Family::Flux3Klein),
            ("SDXL 1.0", Family::Sdxl),
            ("noobai", Family::Illustrious),
            ("Flux.1 D", Family::Other("Flux.1 D".into())),
        ] {
            assert_eq!(Family::from(name.to_owned()), family);
            let stored = serde_json::to_string(&family).unwrap();
            assert_eq!(serde_json::from_str::<Family>(&stored).unwrap(), family);
        }
    }

    #[test]
    fn loras_fit_their_own_family_and_partly_other_sdxl_variants() {
        assert_eq!(Family::ZImage.fits(&Family::ZImage), Fit::Yes);
        assert_eq!(Family::Pony.fits(&Family::Illustrious), Fit::Partly);
        assert_eq!(Family::Sdxl.fits(&Family::ZImage), Fit::No);
        assert_eq!(Family::Other("a".into()).fits(&Family::Other("b".into())), Fit::No);
    }

    #[test]
    fn an_addon_with_only_the_required_fields_can_be_read() {
        let text = r#"{"kind":"lora","file":"a.safetensors","name":"a","size":1}"#;
        let addon: Addon = serde_json::from_str(text).unwrap();
        assert_eq!((addon.strength, addon.favourite, addon.family), (1.0, false, None));
    }
}
