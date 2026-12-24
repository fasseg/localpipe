use std::path::{Path, PathBuf};

use crate::{Error, Result};

/// Every location the app uses. Everything lives inside the project folder, except in an installed
/// app: there the program's own files belong to the system and the data to the user.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProjectPaths {
    root: PathBuf,
    data: PathBuf,
}

impl ProjectPaths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self { data: root.clone(), root }
    }

    /// Uses the project in `LOCALPIPE_HOME` if set, then the files of an installed app, otherwise
    /// searches upwards from the working directory and then from the executable for `catalog.toml`.
    /// `LOCALPIPE_DATA` moves the data in all cases. Ignoring it would open the wrong library.
    pub fn discover() -> Result<Self> {
        let folder = |name| std::env::var_os(name).map(PathBuf::from);
        let data = folder("LOCALPIPE_DATA");
        if let Some(home) = folder("LOCALPIPE_HOME") {
            return Self::search(&home).ok_or(Error::ProjectNotFound(home))?.with_data(data);
        }
        let program = std::env::current_exe().ok();
        if let Some(root) = program.as_deref().and_then(Self::installed) {
            let shared = folder("XDG_DATA_HOME").filter(|path| path.is_absolute());
            let usual = shared
                .or_else(|| Some(std::env::home_dir()?.join(".local/share")))
                .map(|folder| folder.join("localpipe"));
            let data = data.or(usual).ok_or(Error::NoHome)?;
            return Self::new(root).with_data(Some(data));
        }
        let cwd = std::env::current_dir().unwrap_or_default();
        Self::search(&cwd)
            .or_else(|| Self::search(program?.parent()?))
            .ok_or(Error::ProjectNotFound(cwd))?
            .with_data(data)
    }

    fn with_data(self, data: Option<PathBuf>) -> Result<Self> {
        match data {
            Some(data) if !data.is_absolute() => Err(Error::DataNotAbsolute(data)),
            Some(data) => Ok(Self { data, ..self }),
            None => Ok(self),
        }
    }

    /// The program's files if it is installed, for example in `/usr/share` for `/usr/bin`.
    fn installed(program: &Path) -> Option<PathBuf> {
        let files = program.parent()?.parent()?.join("share/localpipe");
        files.join("catalog.toml").is_file().then_some(files)
    }

    fn search(start: &Path) -> Option<Self> {
        start.ancestors().find(|dir| dir.join("catalog.toml").is_file()).map(Self::new)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    /// Where the engine, the models and the library are.
    pub fn data(&self) -> &Path {
        &self.data
    }
    pub fn catalog_file(&self) -> PathBuf {
        self.root.join("catalog.toml")
    }
    pub fn presets_file(&self) -> PathBuf {
        self.root.join("presets.toml")
    }
    pub fn workflows(&self) -> PathBuf {
        self.root.join("workflows")
    }
    /// What characters can do, for exports. The app itself has it built in.
    pub fn movements_file(&self) -> PathBuf {
        self.root.join("movements/movements.glb")
    }
    pub fn models(&self) -> PathBuf {
        self.data.join("models")
    }
    /// Generated images and 3D models that belong to the user.
    pub fn library(&self) -> PathBuf {
        self.data.join("library")
    }
    /// Pictures and masks that jobs start from, named after their content.
    pub fn inputs(&self) -> PathBuf {
        self.library().join("inputs")
    }
    /// A folder for each training, with the stages of its runs.
    pub fn trainings(&self) -> PathBuf {
        self.library().join("trainings")
    }
    /// The nodes that localpipe adds to its engine.
    pub fn nodes(&self) -> PathBuf {
        self.root.join("python/nodes")
    }
    pub fn database_file(&self) -> PathBuf {
        self.library().join("localpipe.db")
    }
    /// Preview pictures of LoRAs and checkpoints.
    pub fn addon_previews(&self) -> PathBuf {
        self.models().join("previews")
    }
    /// API keys, readable only by the user. Not in the library, so that a backup of it is safe.
    pub fn keys_file(&self) -> PathBuf {
        self.runtime().join("keys.json")
    }
    /// The key that agents on other computers need, readable only by the user.
    pub fn agents_key_file(&self) -> PathBuf {
        self.runtime().join("agents.key")
    }
    pub fn setup_script(&self) -> PathBuf {
        self.root.join("scripts/setup.sh")
    }
    pub fn runtime(&self) -> PathBuf {
        self.data.join("runtime")
    }
    /// Held by the program that has the library open.
    pub fn lock_file(&self) -> PathBuf {
        self.runtime().join("localpipe.lock")
    }
    /// Held by a program that is about to open the library, so that no other one gets in between.
    pub fn turn_file(&self) -> PathBuf {
        self.runtime().join("localpipe.next.lock")
    }
    /// Where the program that has the library open answers the MCP servers.
    pub fn socket_file(&self) -> PathBuf {
        self.runtime().join("localpipe.sock")
    }
    pub fn logs(&self) -> PathBuf {
        self.runtime().join("logs")
    }
    pub fn cache(&self) -> PathBuf {
        self.runtime().join("cache")
    }
    pub fn engine_dir(&self) -> PathBuf {
        self.runtime().join("ComfyUI")
    }
    pub fn engine_python(&self) -> PathBuf {
        self.runtime().join("venv-engine/bin/python")
    }
    /// Python programs that work on 3D models.
    pub fn tools(&self) -> PathBuf {
        self.root.join("python/tools")
    }
    pub fn tools_python(&self) -> PathBuf {
        self.runtime().join("venv-tools/bin/python")
    }
    /// Written by `scripts/setup.sh` once the tools are complete, holding their versions.
    pub fn tools_marker(&self) -> PathBuf {
        self.runtime().join("tools-installed")
    }
    /// Working folder of the tools. Disposable.
    pub fn tools_base(&self) -> PathBuf {
        self.runtime().join("tools")
    }
    /// ComfyUI's working folder (input, output, temp, user). Disposable.
    pub fn engine_base(&self) -> PathBuf {
        self.runtime().join("comfy")
    }
    /// Written by `scripts/setup.sh` as its last step, holding the engine commit.
    pub fn engine_marker(&self) -> PathBuf {
        self.runtime().join("engine-installed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installed_app_finds_its_files_next_to_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let (program, files) =
            (dir.path().join("bin/localpipe"), dir.path().join("share/localpipe"));
        assert_eq!(ProjectPaths::installed(&program), None);
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("catalog.toml"), "").unwrap();
        assert_eq!(ProjectPaths::installed(&program), Some(files));
    }

    #[test]
    fn data_is_kept_apart_from_the_program() {
        let paths = ProjectPaths { root: "/usr/share/localpipe".into(), data: "/data".into() };
        for own in [paths.models(), paths.library(), paths.runtime(), paths.keys_file()] {
            assert!(own.starts_with("/data"), "{}", own.display());
        }
        for part in [paths.workflows(), paths.tools(), paths.setup_script(), paths.movements_file()]
        {
            assert!(part.starts_with("/usr/share/localpipe"), "{}", part.display());
        }
        let paths = ProjectPaths::new("/a");
        assert_eq!(paths.library(), Path::new("/a/library"));
        let moved = paths.clone().with_data(Some("/b".into())).unwrap();
        assert_eq!((moved.root(), moved.library()), (Path::new("/a"), "/b/library".into()));
        assert!(matches!(paths.with_data(Some("b".into())), Err(Error::DataNotAbsolute(_))));
    }

    #[test]
    fn finds_the_project_from_a_subfolder() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a/b");
        std::fs::create_dir_all(&nested).unwrap();
        assert_eq!(ProjectPaths::search(&nested), None);
        std::fs::write(dir.path().join("catalog.toml"), "").unwrap();
        assert_eq!(ProjectPaths::search(&nested), Some(ProjectPaths::new(dir.path())));
    }
}
