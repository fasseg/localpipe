//! LoRAs and checkpoints on disk.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use lp_core::{Addon, AddonKind, Catalog, ProjectPaths};
use tokio::sync::watch;

use crate::civitai::small_picture;
use crate::download::check_space;
use crate::files::{self, EXTENSION};
use crate::online::{Details, fetch_picture};
use crate::safetensors::Header;
use crate::web::Web;

/// Folders in folders are searched this deep.
const MAX_DEPTH: usize = 8;
const IMPORT_MARK: &str = ".import-";

pub const KINDS: [AddonKind; 2] = [AddonKind::Lora, AddonKind::Checkpoint];

/// Identifies an add-on.
pub type Key = (AddonKind, String);

pub fn key(addon: &Addon) -> Key {
    (addon.kind, addon.file.clone())
}

pub fn path(models: &Path, kind: AddonKind, file: &str) -> PathBuf {
    models.join(kind.folder()).join(file)
}

/// What is in the folders now.
#[derive(Debug, Default)]
pub struct Scan {
    pub addons: Vec<Addon>,
    /// Files that are damaged or not complete yet.
    pub unusable: Vec<String>,
}

/// Known files of the same size are not opened again.
pub fn scan(models: &Path, catalog: &Catalog, known: &BTreeMap<Key, Addon>) -> Scan {
    let mut scan = Scan::default();
    for kind in KINDS {
        for file in find_files(&models.join(kind.folder())) {
            let owner = catalog
                .models
                .iter()
                .find(|model| model.files.iter().any(|f| f.dest == dest(kind, &file)));
            if let Some(model) = owner {
                let usable = model.family.is_some() && model.is_installed(models);
                let entry = model.files.iter().find(|f| f.dest == dest(kind, &file));
                scan.addons.extend(entry.filter(|_| usable).map(|entry| Addon {
                    name: model.name.clone(),
                    family: model.family.clone(),
                    sha256: Some(entry.sha256.to_ascii_lowercase()),
                    from_catalog: true,
                    ..new_addon(kind, file, entry.size)
                }));
                continue;
            }
            let path = path(models, kind, &file);
            let size = files::length(&path);
            let same = known.get(&(kind, file.clone()));
            if let Some(addon) = same.filter(|a| a.size == size && !a.from_catalog) {
                scan.addons.push(addon.clone());
                continue;
            }
            match Header::read(&path) {
                Ok(header) => {
                    let family = header.family();
                    scan.addons.push(Addon { family, ..new_addon(kind, file, size) });
                }
                Err(e) => {
                    tracing::warn!("{} is not used: {e}", path.display());
                    scan.unusable.push(file);
                }
            }
        }
    }
    scan
}

/// Paths relative to `folder`. Follows links, because people keep models on other disks.
fn find_files(folder: &Path) -> Vec<String> {
    fn search(folder: &Path, prefix: &str, seen: &mut HashSet<PathBuf>, found: &mut Vec<String>) {
        // Links can form a circle.
        let is_new = folder.canonicalize().is_ok_and(|real| seen.insert(real));
        if !is_new || prefix.matches('/').count() > MAX_DEPTH {
            return;
        }
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(name) = entry.file_name().into_string() else { continue };
            let path = entry.path();
            if name.starts_with('.') {
                continue;
            } else if path.is_dir() {
                search(&path, &format!("{prefix}{name}/"), seen, found);
            } else if name.ends_with(EXTENSION) && path.is_file() {
                found.push(format!("{prefix}{name}"));
            }
        }
    }
    let mut found = vec![];
    search(folder, "", &mut HashSet::new(), &mut found);
    found.sort();
    found
}

fn dest(kind: AddonKind, file: &str) -> PathBuf {
    Path::new(kind.folder()).join(file)
}

fn new_addon(kind: AddonKind, file: String, size: u64) -> Addon {
    Addon {
        kind,
        name: name_from_file(&file),
        file,
        version: String::new(),
        family: None,
        size,
        sha256: None,
        trigger_words: vec![],
        tags: vec![],
        preview: None,
        source: None,
        sell_images: None,
        favourite: false,
        strength: 1.0,
        adult: false,
        from_catalog: false,
    }
}

pub fn name_from_file(file: &str) -> String {
    let name = file.rsplit('/').next().unwrap_or(file);
    name.strip_suffix(EXTENSION).unwrap_or(name).to_owned()
}

/// Moves a finished file into the folder of its kind. Returns the new name.
pub fn place(
    source: &Path,
    kind: AddonKind,
    name: &str,
    models: &Path,
    catalog: &Catalog,
) -> io::Result<String> {
    let belongs_to_catalog = |name: &str| {
        let dest = dest(kind, name);
        catalog.models.iter().any(|model| model.files.iter().any(|file| file.dest == dest))
    };
    files::place(source, &models.join(kind.folder()), name, belongs_to_catalog)
}

/// An add-on with everything a host knows about it. Values that the user changed stay as they are.
pub fn with_details(addon: Addon, details: Details, header: Option<&Header>) -> Addon {
    let is_original_name = addon.name == name_from_file(&addon.file);
    // The family in the file is only a guess. Another value comes from the user or from a host.
    let guess = header.and_then(Header::family);
    let is_better = lp_core::Family::USABLE.contains(&details.family) || addon.family.is_none();
    let replace_family = is_better && (addon.family == guess || addon.family.is_none());
    Addon {
        name: if is_original_name { details.name } else { addon.name },
        version: details.version,
        family: if replace_family { Some(details.family) } else { addon.family },
        trigger_words: if addon.trigger_words.is_empty() {
            details.trigger_words
        } else {
            addon.trigger_words
        },
        tags: if addon.tags.is_empty() { details.tags } else { addon.tags },
        source: Some(details.source),
        sell_images: details.sell_images.or(addon.sell_images),
        adult: details.adult,
        ..addon
    }
}

/// Copies a file of the user into the models folder, under its own name or another one. None if it
/// was stopped.
pub fn import(
    paths: &ProjectPaths,
    catalog: &Catalog,
    kind: AddonKind,
    source: &Path,
    name: Option<&str>,
    stopped: &watch::Receiver<bool>,
) -> Result<Option<Addon>, String> {
    let own_name = || source.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = name.map_or_else(own_name, str::to_owned);
    let models = paths.models();
    let folder = models.join(kind.folder());
    let unusable =
        |_| format!("{name} is not a usable model file. Choose a complete .safetensors file.");
    let header = Header::read(source).map_err(unusable)?;
    let failed = |e: io::Error| format!("{name} could not be copied: {e}");
    std::fs::create_dir_all(&folder).map_err(failed)?;
    let size = files::length(source);
    check_space(&folder, size)?;

    let temporary = folder.join(format!("{IMPORT_MARK}{}", unique_number()));
    let copied = files::copy(source, &temporary, stopped).map_err(failed).and_then(|hash| {
        let Some(hash) = hash else { return Ok(None) };
        Header::read(&temporary).map_err(unusable)?;
        let file = place(&temporary, kind, &name, &models, catalog).map_err(failed)?;
        let family = header.family();
        Ok(Some(Addon { family, sha256: Some(hash), ..new_addon(kind, file, size) }))
    });
    let _ = files::remove(&temporary);
    copied
}

fn unique_number() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Deletes copies that were cut off when the app was killed. Call before the first import.
pub fn remove_leftovers(models: &Path) {
    for kind in KINDS {
        for entry in std::fs::read_dir(models.join(kind.folder())).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(IMPORT_MARK) {
                let _ = files::remove(&entry.path());
            }
        }
    }
}

/// Saves a small picture for the file with this hash. Returns its path.
pub async fn save_preview(
    web: &Web,
    folder: &Path,
    picture: Option<String>,
    sha256: &str,
) -> Option<PathBuf> {
    let picture = fetch_picture(web, &small_picture(&picture?)).await?;
    let extension = match picture[0] {
        0xff => "jpg",
        0x89 => "png",
        _ => "webp",
    };
    let file = folder.join(format!("{sha256}.{extension}"));
    files::write(&file, &picture)
        .inspect_err(|e| tracing::warn!("{}: {e}", file.display()))
        .is_ok()
        .then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safetensors::tests::file;
    use lp_core::{AddonSource, Family};
    use serde_json::json;

    fn details() -> Details {
        Details {
            name: "Paper Houses".into(),
            version: "v2".into(),
            family: Family::Pony,
            trigger_words: vec!["paper".into()],
            tags: vec!["style".into()],
            source: AddonSource { host: "a".into(), model: 1, version: 2 },
            sell_images: Some(true),
            adult: false,
            picture: None,
        }
    }

    fn header(family: &str) -> Header {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        std::fs::write(&path, file(&json!({"ss_base_model_version": family}), &[("a", &[1])]))
            .unwrap();
        Header::read(&path).unwrap()
    }

    #[test]
    fn details_fill_what_the_user_did_not_change() {
        let header = header("sdxl");
        let found = Addon {
            family: Some(Family::Sdxl),
            favourite: true,
            strength: 0.5,
            ..new_addon(AddonKind::Lora, "sub/paper_v2.safetensors".into(), 1)
        };
        assert_eq!(found.name, "paper_v2");
        let known = with_details(found.clone(), details(), Some(&header));
        assert_eq!((known.name.as_str(), known.version.as_str()), ("Paper Houses", "v2"));
        assert_eq!(
            (&known.family, &known.trigger_words[..]),
            (&Some(Family::Pony), &["paper".to_owned()][..])
        );
        assert_eq!((known.favourite, known.strength), (true, 0.5));

        let changed = Addon {
            name: "My houses".into(),
            family: Some(Family::Illustrious),
            trigger_words: vec!["mine".into()],
            ..found.clone()
        };
        let known = with_details(changed.clone(), details(), Some(&header));
        assert_eq!((&known.name, &known.family), (&changed.name, &changed.family));
        assert_eq!(known.trigger_words, changed.trigger_words);
        assert_eq!(known.source, Some(details().source));

        let vague = Details { family: Family::Other("Other".into()), ..details() };
        let known = with_details(found, vague, Some(&header));
        assert_eq!(
            known.family,
            Some(Family::Sdxl),
            "a recognised family is better than \"Other\""
        );
    }

    #[test]
    fn circular_links_and_hidden_files_do_not_disturb_the_search() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        std::fs::create_dir_all(root.join("sub/deep")).unwrap();
        for name in ["b.safetensors", "sub/deep/a.safetensors", ".hidden.safetensors", "x.part"] {
            std::fs::write(root.join(name), "").unwrap();
        }
        std::os::unix::fs::symlink(root, root.join("sub/loop")).unwrap();
        assert_eq!(find_files(root), ["b.safetensors", "sub/deep/a.safetensors"]);
    }
}
