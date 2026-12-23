//! Starting points for common kinds of pictures, from `presets.toml`.

use std::path::Path;

use serde::Deserialize;

use crate::{Error, Family, Result};

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    /// One short line.
    pub description: String,
    /// Text around the user's words, which replace `{prompt}`.
    pub template: String,
    /// What to avoid. Only SDXL models use it.
    #[serde(default)]
    pub negative: String,
    pub width: u32,
    pub height: u32,
    /// The model it was made for. Other models can use it too.
    #[serde(default)]
    pub family: Option<Family>,
}

impl Preset {
    pub fn load_all(path: &Path) -> Result<Vec<Self>> {
        #[derive(Deserialize)]
        struct File {
            #[serde(rename = "preset", default)]
            presets: Vec<Preset>,
        }
        let text = std::fs::read_to_string(path)
            .map_err(|source| Error::Read { path: path.to_owned(), source })?;
        let file: File = toml::from_str(&text).map_err(|e| Error::Presets(e.to_string()))?;
        for (index, preset) in file.presets.iter().enumerate() {
            let problem = if !preset.template.contains("{prompt}") {
                "has no {prompt} in its template"
            } else if file.presets[..index].iter().any(|other| other.id == preset.id) {
                "exists twice"
            } else {
                continue;
            };
            return Err(Error::Presets(format!("the preset {} {problem}", preset.id)));
        }
        Ok(file.presets)
    }

    pub fn apply(&self, prompt: &str) -> String {
        self.template.replace("{prompt}", prompt.trim().trim_end_matches(['.', ',']))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_presets_are_valid() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../presets.toml");
        let presets = Preset::load_all(&path).unwrap();
        assert!(presets.len() >= 6);
        for preset in &presets {
            assert!(preset.apply("a red fox.").contains("a red fox"), "{}", preset.id);
            assert_eq!((preset.width % 16, preset.height % 16), (0, 0), "{}", preset.id);
        }
    }

    #[test]
    fn a_template_without_a_place_for_the_prompt_is_refused() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let text =
            "[[preset]]\nid='a'\nname='A'\ndescription='d'\ntemplate='x'\nwidth=16\nheight=16";
        std::fs::write(file.path(), text).unwrap();
        assert!(matches!(Preset::load_all(file.path()), Err(Error::Presets(_))));
    }
}
