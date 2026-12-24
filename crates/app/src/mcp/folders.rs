//! Which files agents may read and write: only those in the folders of the project.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use anyhow::bail;
use lp_core::{ExportProfile, ProjectPaths};

/// All paths are free of links.
#[derive(Debug, Clone)]
pub struct Folders {
    /// The first one is where relative paths begin.
    allowed: Vec<PathBuf>,
    /// localpipe's own data. It can lie inside of an allowed folder.
    own: Vec<PathBuf>,
}

impl Folders {
    /// Without `wanted` it is the project that the agent works on. It can be that there is none.
    pub fn find(wanted: &[PathBuf], paths: &ProjectPaths) -> anyhow::Result<Self> {
        if wanted.is_empty() {
            let project = std::env::var_os("CLAUDE_PROJECT_DIR").map(PathBuf::from);
            let places = project.into_iter().chain(std::env::current_dir());
            return Ok(Self::usual(places, home().as_deref(), paths));
        }
        Self::given(wanted, paths)
    }

    /// Exactly these, which can be none at all.
    pub fn given(wanted: &[PathBuf], paths: &ProjectPaths) -> anyhow::Result<Self> {
        Self::chosen(wanted, home().as_deref(), paths)
    }

    fn chosen(
        wanted: &[PathBuf],
        home: Option<&Path>,
        paths: &ProjectPaths,
    ) -> anyhow::Result<Self> {
        let mut folders = Self { allowed: Vec::new(), own: own(paths) };
        for folder in wanted {
            let Some(real) = real_folder(folder) else {
                bail!("the folder {} does not exist", folder.display());
            };
            if !folders.is_suitable(&real, home) {
                bail!(
                    "agents cannot get {}. Choose the folder of one project, not the whole home \
                     folder and not the data of localpipe",
                    folder.display()
                );
            }
            folders.allowed.push(real);
        }
        Ok(folders)
    }

    fn usual(
        places: impl Iterator<Item = PathBuf>,
        home: Option<&Path>,
        paths: &ProjectPaths,
    ) -> Self {
        let mut folders = Self { allowed: Vec::new(), own: own(paths) };
        let found = places
            .filter_map(|place| real_folder(&place))
            .find(|place| folders.is_suitable(place, home));
        folders.allowed.extend(found);
        folders
    }

    fn is_suitable(&self, folder: &Path, home: Option<&Path>) -> bool {
        // A folder above the home folder gives even more away.
        let is_home = home.is_some_and(|home| home.starts_with(folder));
        folder.parent().is_some() && !is_home && !self.is_own(folder)
    }

    fn is_own(&self, path: &Path) -> bool {
        self.own.iter().any(|own| path.starts_with(own))
    }

    pub fn allowed(&self) -> &[PathBuf] {
        &self.allowed
    }

    /// The engine that the files of the project belong to.
    pub fn engine(&self) -> Option<ExportProfile> {
        let project = self.allowed.first()?;
        if project.join("project.godot").is_file() {
            return Some(ExportProfile::Godot);
        }
        if project.join("ProjectSettings/ProjectVersion.txt").is_file() {
            return Some(ExportProfile::Unity);
        }
        let is_unreal = |file: std::fs::DirEntry| {
            Path::new(&file.file_name()).extension().is_some_and(|end| end == "uproject")
        };
        let mut files = std::fs::read_dir(project).ok()?.flatten();
        files.any(is_unreal).then_some(ExportProfile::Unreal)
    }

    /// A file that exists and may be read. Errors are sentences for the agent.
    pub fn file(&self, text: &str) -> Result<PathBuf, String> {
        let path = self.full(text)?;
        let real = path
            .canonicalize()
            .map_err(|_| format!("There is no file {}. Check the path.", path.display()))?;
        self.check(&real, text)?;
        if !real.is_file() {
            return Err(format!("{} is not a file.", path.display()));
        }
        Ok(real)
    }

    /// A folder that may be written to. It does not have to exist yet.
    pub fn target(&self, text: &str) -> Result<PathBuf, String> {
        self.writable(&self.full(text)?, text)
    }

    /// The same for something in a folder from [`Self::target`], which could be a link.
    pub fn inside(&self, folder: &Path, name: &str) -> Result<PathBuf, String> {
        let path = folder.join(name);
        self.writable(&path, &path.to_string_lossy())
    }

    fn writable(&self, path: &Path, text: &str) -> Result<PathBuf, String> {
        // Links can only be followed in the part that exists.
        let mut missing: Vec<OsString> = Vec::new();
        let mut known = path;
        while known.symlink_metadata().is_err() {
            let (Some(name), Some(parent)) = (known.file_name(), known.parent()) else { break };
            missing.push(name.to_owned());
            known = parent;
        }
        let real = known
            .canonicalize()
            .map_err(|_| format!("{} cannot be opened. Choose another folder.", known.display()))?;
        let real = missing.iter().rev().fold(real, |path, name| path.join(name));
        self.check(&real, text)?;
        Ok(real)
    }

    fn full(&self, text: &str) -> Result<PathBuf, String> {
        let path = Path::new(text.trim());
        if path.as_os_str().is_empty() {
            return Err("The path is empty. Give a path in the project.".into());
        }
        if path.components().any(|part| part == Component::ParentDir) {
            return Err(format!("Paths with \"..\" are not allowed: {text}. {}", self.explain()));
        }
        match self.allowed.first() {
            Some(project) => Ok(project.join(path)),
            None => Err(self.explain()),
        }
    }

    fn check(&self, real: &Path, text: &str) -> Result<(), String> {
        if self.is_own(real) {
            return Err(format!(
                "{text} belongs to localpipe itself. Name results by their id, and export them \
                 into the project."
            ));
        }
        if self.allowed.iter().any(|folder| real.starts_with(folder)) {
            return Ok(());
        }
        Err(format!("{text} is outside of the project. {}", self.explain()))
    }

    fn explain(&self) -> String {
        let names: Vec<String> =
            self.allowed.iter().map(|folder| folder.display().to_string()).collect();
        if names.is_empty() {
            return "localpipe may not use any folder here. Tell the user to start the agent in \
                    the folder of the project, or to add `--folder PATH` after `localpipe mcp` in \
                    the settings of the MCP server. For agents on another computer, the user \
                    chooses the folder in localpipe, under Agents on the Settings page."
                .into();
        }
        format!("localpipe may only use files in {}.", names.join(" and "))
    }
}

fn home() -> Option<PathBuf> {
    real_folder(&std::env::home_dir()?)
}

fn real_folder(path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok().filter(|path| path.is_dir())
}

/// Those that do not exist yet are found through the folder that they will be in.
fn own(paths: &ProjectPaths) -> Vec<PathBuf> {
    let data = paths.data().canonicalize().unwrap_or(paths.data().to_owned());
    // In an installed app, nothing else is in the folder for data.
    let all = (paths.data() != paths.root()).then(|| data.clone());
    [paths.library(), paths.models(), paths.runtime()]
        .into_iter()
        .map(|folder| match folder.strip_prefix(paths.data()) {
            Ok(name) => folder.canonicalize().unwrap_or(data.join(name)),
            Err(_) => folder,
        })
        .chain(all)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Place {
        _folder: tempfile::TempDir,
        root: PathBuf,
        paths: ProjectPaths,
    }

    /// A home folder with a game and with localpipe in it.
    fn place() -> Place {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        for name in ["home/game/art", "home/other", "home/localpipe/library"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        for name in ["home/game/art/a.png", "home/other/b.png", "home/localpipe/library/c.png"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        let paths = ProjectPaths::new(root.join("home/localpipe"));
        Place { _folder: folder, root, paths }
    }

    fn game(place: &Place) -> Folders {
        Folders::chosen(&[place.root.join("home/game")], None, &place.paths).unwrap()
    }

    #[test]
    fn only_a_project_can_be_the_usual_folder() {
        let place = place();
        let home = place.root.join("home");
        let usual = |tries: &[&str]| {
            let tries = tries.iter().map(|name| place.root.join(name));
            Folders::usual(tries, Some(&home), &place.paths).allowed
        };
        assert_eq!(usual(&["home/game", "home/other"]), [home.join("game")]);
        assert_eq!(usual(&["home", "home/other"]), [home.join("other")]);
        for wrong in ["", "/", "home", "home/missing", "home/localpipe/library"] {
            assert!(usual(&[wrong]).is_empty(), "{wrong}");
            let wanted = [place.root.join(wrong)];
            assert!(Folders::chosen(&wanted, Some(&home), &place.paths).is_err(), "{wrong}");
        }
        let none = Folders::usual(std::iter::empty(), Some(&home), &place.paths);
        assert!(none.file("a.png").unwrap_err().contains("--folder PATH"));
        assert!(none.target("assets").is_err());
    }

    #[test]
    fn files_outside_of_the_project_stay_closed() {
        let place = place();
        let (folders, home) = (game(&place), place.root.join("home"));
        let file = home.join("game/art/a.png");
        assert_eq!(folders.file("art/a.png"), Ok(file.clone()));
        assert_eq!(folders.file(file.to_str().unwrap()), Ok(file));

        symlink(home.join("other"), home.join("game/away")).unwrap();
        symlink(home.join("other/b.png"), home.join("game/b.png")).unwrap();
        for wrong in ["../other/b.png", "art/../../other/b.png", "away/b.png", "b.png", "art", ""] {
            assert!(folders.file(wrong).is_err(), "{wrong}");
        }
        assert!(folders.file(home.join("other/b.png").to_str().unwrap()).is_err());
        assert!(folders.file("art/no.png").unwrap_err().contains("There is no file"));
    }

    #[test]
    fn exports_stay_in_the_project() {
        let place = place();
        let (folders, home) = (game(&place), place.root.join("home"));
        assert_eq!(folders.target("new/deep"), Ok(home.join("game/new/deep")));
        assert_eq!(folders.target("."), Ok(home.join("game")));

        symlink(home.join("other"), home.join("game/away")).unwrap();
        symlink(home.join("nowhere"), home.join("game/broken")).unwrap();
        for wrong in ["../x", "new/../../x", "away", "away/new", "broken", "broken/x", "/tmp"] {
            assert!(folders.target(wrong).is_err(), "{wrong}");
        }
        assert!(folders.inside(&home.join("game"), "away").is_err(), "a link in the target");
        assert!(folders.inside(&home.join("game"), "crate_godot").is_ok());
    }

    #[test]
    fn the_data_of_localpipe_is_closed_even_inside_of_the_project() {
        let place = place();
        let wanted = [place.root.join("home/localpipe")];
        let folders = Folders::chosen(&wanted, None, &place.paths).unwrap();
        assert!(folders.file("library/c.png").unwrap_err().contains("by their id"));
        assert!(folders.target("runtime/x").is_err(), "also before it exists");
        assert!(folders.target("assets").is_ok());
    }

    #[test]
    fn the_engine_is_seen_in_the_files() {
        let place = place();
        let folders = game(&place);
        let project = place.root.join("home/game");
        assert_eq!(folders.engine(), None);
        std::fs::write(project.join("Game.uproject"), "").unwrap();
        assert_eq!(folders.engine(), Some(ExportProfile::Unreal));
        std::fs::write(project.join("project.godot"), "").unwrap();
        assert_eq!(folders.engine(), Some(ExportProfile::Godot));
    }
}
