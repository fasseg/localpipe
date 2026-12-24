//! Writes a prepared 3D model, a character, a material or building pieces into a folder of the user, in the form
//! that a game engine expects.

use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lp_core::api::Export;
use lp_core::asset::PREPARE;
use lp_core::material::{FINISH, PIECES};
use lp_core::rig::RIG;
use lp_core::{ExportProfile, Movement, ProjectPaths};
use serde::Serialize;
use tokio::sync::{Mutex, watch};

use crate::tools::{Tools, Workspace};

/// The working folder. There is only one export at a time.
const WORKSPACE: &str = "export";

/// What is exported, by the kind of job. The paths are absolute.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Source {
    Model {
        model: PathBuf,
    },
    /// A model with a skeleton.
    Character {
        model: PathBuf,
        #[serde(skip_serializing_if = "Option::is_none")]
        movements: Option<Movements>,
    },
    Material {
        base_color: PathBuf,
        normal: PathBuf,
        orm: PathBuf,
        height: PathBuf,
        size: f64,
    },
    Pieces {
        model: PathBuf,
        grid: f64,
    },
}

/// What a character is able to do in the game.
#[derive(Debug, Serialize)]
pub struct Movements {
    /// Holds the movements under their ids.
    file: PathBuf,
    list: Vec<Listed>,
}

#[derive(Debug, Serialize)]
struct Listed {
    id: &'static str,
    name: &'static str,
    loops: bool,
}

impl Movements {
    /// `None` without any. The error is the first id that no movement has.
    pub fn new(paths: &ProjectPaths, ids: &[String]) -> Result<Option<Self>, String> {
        let mut list: Vec<Listed> = Vec::new();
        for id in ids {
            let Movement { id, name, loops, .. } = Movement::find(id).ok_or(id)?;
            if !list.iter().any(|other| other.id == id) {
                list.push(Listed { id, name, loops: *loops });
            }
        }
        Ok((!list.is_empty()).then(|| Self { file: paths.movements_file(), list }))
    }
}

impl Source {
    /// The kind of job that it comes from.
    fn workflow(&self) -> &'static str {
        match self {
            Self::Model { .. } => PREPARE,
            Self::Character { .. } => RIG,
            Self::Material { .. } => FINISH,
            Self::Pieces { .. } => PIECES,
        }
    }

    /// The program in `python/tools`.
    fn tool(&self) -> &'static str {
        match self {
            Self::Model { .. } => "export",
            Self::Character { .. } => "export_character",
            Self::Material { .. } => "export_material",
            Self::Pieces { .. } => "export_pieces",
        }
    }
}

pub struct Exporter {
    pub paths: ProjectPaths,
    pub tools: Tools,
    pub source: Source,
    /// Safe to use in file names.
    pub name: String,
    pub profile: ExportProfile,
    pub folder: PathBuf,
    pub replace: bool,
    /// Held during an export, because two of them might write to the same folder.
    pub turn: Arc<Mutex<()>>,
    pub stop: watch::Receiver<bool>,
}

/// What the tool reads.
#[derive(Serialize)]
struct Request<'a> {
    #[serde(flatten)]
    source: &'a Source,
    output: PathBuf,
    name: &'a str,
    profile: ExportProfile,
}

impl Exporter {
    /// None if the app is closing.
    pub async fn run(mut self) -> Option<Export> {
        let turn = self.turn.clone();
        let _turn = turn.lock().await;
        self.export().await.unwrap_or_else(|message| Some(Export::Failed(message)))
    }

    async fn export(&mut self) -> Result<Option<Export>, String> {
        let target = self.folder.join(self.profile.folder(self.source.workflow(), &self.name));
        let explain = |e: io::Error| explain(&e, &self.folder);
        std::fs::read_dir(&self.folder).map_err(explain)?;
        if target.symlink_metadata().is_ok() {
            if !target.is_dir() {
                return Err(format!(
                    "There is already a file called {}. Move it away or choose another folder.",
                    target.display()
                ));
            }
            let is_empty = std::fs::read_dir(&target).map_err(explain)?.next().is_none();
            if !is_empty && !self.replace {
                return Ok(Some(Export::Exists(target)));
            }
        }

        let workspace = Workspace::create(&self.paths, WORKSPACE).map_err(|e| e.message)?;
        let output = workspace.output();
        let request = Request {
            source: &self.source,
            output: output.clone(),
            name: &self.name,
            profile: self.profile,
        };
        let tool = self.source.tool();
        let files = self.tools.run(tool, &request, &workspace, &mut self.stop, |_| {}).await;
        let files = files.map_err(|e| {
            tracing::warn!("export failed: {}", e.detail.unwrap_or_default());
            e.message
        })?;
        let Some(files) = files else { return Ok(None) };
        let folder = target.clone();
        let placed = tokio::task::spawn_blocking(move || place(&files, &output, &folder)).await;
        let files = placed
            .map_err(|e| format!("The files could not be saved: {e}"))?
            .map_err(|e| self::explain(&e, &self.folder))?;
        Ok(Some(Export::Done { folder: target, files }))
    }
}

fn explain(e: &io::Error, folder: &Path) -> String {
    let folder = folder.display();
    match e.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => {
            format!("The folder {folder} does not exist any more. Choose another one.")
        }
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
            format!("localpipe is not allowed to write to {folder}. Choose another folder.")
        }
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            format!("There is not enough space in {folder}. Free some space and export again.")
        }
        _ => format!("The files could not be written to {folder}: {e}"),
    }
}

/// Copies files from `source` into `target`, which is created if necessary. Replaces files with the
/// same name and leaves all others alone. If something fails before the last file is complete,
/// `target` stays as it was.
fn place(files: &[PathBuf], source: &Path, target: &Path) -> io::Result<Vec<PathBuf>> {
    let is_new = match std::fs::create_dir(target) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
        created => created.is_ok(),
    };
    let targets: Vec<PathBuf> = files.iter().map(|file| target.join(file)).collect();
    let placed = files
        .iter()
        .zip(&targets)
        .try_for_each(|(file, target)| copy(&source.join(file), &temporary(target)))
        .and_then(|()| {
            targets.iter().try_for_each(|target| std::fs::rename(temporary(target), target))
        });
    if let Err(e) = placed {
        for path in &targets {
            let _ = std::fs::remove_file(temporary(path));
            // Only removes empty folders.
            for folder in path.ancestors().skip(1).take_while(|f| is_new && f.starts_with(target)) {
                let _ = std::fs::remove_dir(folder);
            }
        }
        return Err(e);
    }
    Ok(targets)
}

/// Lies next to the file, because renaming only works inside one file system.
fn temporary(target: &Path) -> PathBuf {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    target.with_file_name(format!(".{name}.localpipe-part"))
}

/// Unlike `std::fs::copy`, this does not set permissions, which some file systems refuse.
fn copy(source: &Path, target: &Path) -> io::Result<()> {
    std::fs::create_dir_all(target.parent().unwrap_or(target))?;
    let mut output = File::create(target)?;
    io::copy(&mut File::open(source)?, &mut output)?;
    // Some file systems only report a full disk here.
    output.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_keeps_other_files_and_fails_without_a_trace() {
        let dir = tempfile::tempdir().unwrap();
        let (source, target) = (dir.path().join("source"), dir.path().join("target"));
        std::fs::create_dir_all(source.join("textures")).unwrap();
        std::fs::write(source.join("a.glb"), "new").unwrap();
        std::fs::write(source.join("textures/a.png"), "new").unwrap();
        let files = ["a.glb".into(), "textures/a.png".into()];

        let gone = ["a.glb".into(), "gone.glb".into()];
        assert!(place(&gone, &source, &target).is_err());
        assert!(!target.exists());

        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("a.glb"), "old").unwrap();
        std::fs::write(target.join("notes.txt"), "mine").unwrap();
        assert!(place(&gone, &source, &target).is_err());
        assert_eq!(std::fs::read_to_string(target.join("a.glb")).unwrap(), "old");
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 2);

        let placed = place(&files, &source, &target).unwrap();
        assert_eq!(placed, files.map(|file: PathBuf| target.join(file)));
        for file in placed {
            assert_eq!(std::fs::read_to_string(file).unwrap(), "new");
        }
        assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "mine");
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 3);
    }

    #[test]
    fn the_request_holds_the_files_of_its_kind() {
        let source = Source::Pieces { model: "/library/pieces.glb".into(), grid: 2.0 };
        let request = Request {
            source: &source,
            output: "/out".into(),
            name: "house",
            profile: ExportProfile::Unity,
        };
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            serde_json::json!({"model": "/library/pieces.glb", "grid": 2.0, "output": "/out",
                "name": "house", "profile": "unity"})
        );
        assert_eq!(source.tool(), "export_pieces");
    }

    #[test]
    fn a_character_gets_the_movements_that_were_chosen() {
        let paths = ProjectPaths::new("/app");
        let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        let request = |chosen: &[&str]| {
            let movements = Movements::new(&paths, &ids(chosen)).unwrap();
            serde_json::to_value(Source::Character { model: "/a.glb".into(), movements }).unwrap()
        };
        assert_eq!(request(&[]), serde_json::json!({"model": "/a.glb"}));
        assert_eq!(
            request(&["walk", "punch", "walk"]),
            serde_json::json!({"model": "/a.glb", "movements": {
                "file": "/app/movements/movements.glb",
                "list": [{"id": "walk", "name": "Walk", "loops": true},
                    {"id": "punch", "name": "Punch: left hand", "loops": false}]}})
        );
        assert_eq!(Movements::new(&paths, &ids(&["walk", "fly"])).unwrap_err(), "fly");
    }

    #[test]
    fn failures_become_sentences() {
        let text = |kind: ErrorKind| explain(&kind.into(), Path::new("/games"));
        assert!(text(ErrorKind::NotFound).contains("/games does not exist"));
        assert!(text(ErrorKind::PermissionDenied).contains("not allowed"));
        assert!(text(ErrorKind::StorageFull).contains("space"));
    }
}
