use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::{Error, Family, Result};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Catalog {
    #[serde(rename = "model", default)]
    pub models: Vec<Model>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    #[serde(rename = "use")]
    pub purpose: String,
    pub licence: String,
    /// "yes", "no" or "limited".
    pub commercial: String,
    /// Set for models that can be chosen like the user's own checkpoints.
    #[serde(default)]
    pub family: Option<Family>,
    /// The user must accept the licence on the model's page, and the download needs their key.
    #[serde(default)]
    pub gated: bool,
    pub repo: String,
    pub revision: String,
    #[serde(rename = "file")]
    pub files: Vec<ModelFile>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ModelFile {
    /// Path inside the Hugging Face repository.
    pub path: String,
    /// Path relative to the models folder.
    pub dest: PathBuf,
    pub size: u64,
    pub sha256: String,
}

impl Catalog {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|source| Error::Read { path: path.to_owned(), source })?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let catalog: Self = toml::from_str(text).map_err(|e| Error::Catalog(e.to_string()))?;
        let mut ids = HashSet::new();
        for model in &catalog.models {
            if !ids.insert(&model.id) {
                return Err(Error::Catalog(format!("duplicate model id {}", model.id)));
            }
            for file in &model.files {
                let plain = file.dest.components().all(|c| matches!(c, Component::Normal(_)));
                if !plain || file.dest.as_os_str().is_empty() {
                    return Err(Error::Catalog(format!("unsafe path {}", file.dest.display())));
                }
                if file.sha256.len() != 64 || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Error::Catalog(format!("bad SHA-256 for {}", file.path)));
                }
            }
        }
        Ok(catalog)
    }

    pub fn get(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.id == id)
    }
}

impl Model {
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// True if every file exists with its full size. Hashes are checked once, on download.
    pub fn is_installed(&self, models_dir: &Path) -> bool {
        self.files.iter().all(|f| f.is_installed(models_dir))
    }

    /// Bytes already on disk, including partial downloads.
    pub fn bytes_present(&self, models_dir: &Path) -> u64 {
        let len = |p: PathBuf| std::fs::metadata(p).map_or(0, |m| m.len());
        self.files
            .iter()
            .map(|f| {
                if f.is_installed(models_dir) {
                    f.size
                } else {
                    len(f.partial_path(models_dir)).min(f.size)
                }
            })
            .sum()
    }

    /// The page where a person can read about the model and accept its licence.
    pub fn page(&self) -> String {
        format!("https://huggingface.co/{}", self.repo)
    }

    pub fn url(&self, file: &ModelFile) -> String {
        format!("https://huggingface.co/{}/resolve/{}/{}", self.repo, self.revision, file.path)
    }
}

impl ModelFile {
    pub fn full_path(&self, models_dir: &Path) -> PathBuf {
        models_dir.join(&self.dest)
    }

    /// Same naming as `scripts/fetch-models.sh`, so either can resume the other's downloads.
    pub fn partial_path(&self, models_dir: &Path) -> PathBuf {
        let mut name = self.full_path(models_dir).into_os_string();
        name.push(".part");
        name.into()
    }

    pub fn is_installed(&self, models_dir: &Path) -> bool {
        std::fs::metadata(self.full_path(models_dir)).is_ok_and(|m| m.len() == self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, dest: &str) -> String {
        format!(
            "[[model]]\nid='{id}'\nname='n'\nuse='u'\nlicence='l'\ncommercial='yes'\nrepo='o/r'\n\
             revision='abc'\n[[model.file]]\npath='p/f.bin'\ndest='{dest}'\nsize=4\nsha256='{}'\n",
            "a".repeat(64)
        )
    }

    #[test]
    fn the_shipped_catalogue_is_valid() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalog.toml");
        let catalog = Catalog::load(&path).unwrap();
        assert!(catalog.get("z-image-turbo-int8").is_some());
        assert!(catalog.get("nope").is_none());
    }

    #[test]
    fn rejects_paths_outside_the_models_folder_and_duplicates() {
        for dest in ["../x", "/etc/x", "a/../../x", ""] {
            assert!(Catalog::parse(&entry("a", dest)).is_err(), "{dest}");
        }
        assert!(Catalog::parse(&(entry("a", "x") + &entry("a", "y"))).is_err());
    }

    #[test]
    fn tracks_partial_and_complete_files() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::parse(&entry("a", "sub/f.bin")).unwrap();
        let (model, file) = (&catalog.models[0], &catalog.models[0].files[0]);
        assert_eq!(model.url(file), "https://huggingface.co/o/r/resolve/abc/p/f.bin");
        assert_eq!(model.bytes_present(dir.path()), 0);
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(file.partial_path(dir.path()), "12").unwrap();
        assert_eq!(model.bytes_present(dir.path()), 2);
        assert!(!model.is_installed(dir.path()));
        std::fs::write(file.full_path(dir.path()), "1234").unwrap();
        assert_eq!(model.bytes_present(dir.path()), 4);
        assert!(model.is_installed(dir.path()));
    }
}
