//! What all tools share: the library, what is installed, and the pictures that agents name.

use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use lp_core::agent::{Answer, Ask, Overview};
use lp_core::{AddonKind, Catalog, Family, Job, JobId, JobStatus, Model, Preset, ProjectPaths};
use lp_engine::agent::Library;

use super::answer::word;
use super::folders::Folders;
use super::params::Picture;
use super::work::Works;
use crate::effects;
use crate::format;
use crate::state::create::{Known, Measured, Source};
use crate::state::made::{What, file_of, is_kept, what};
use crate::state::workflow::{Base, Templates};

/// Every error on the way to an agent is a sentence that says what to do.
pub type Told<T> = Result<T, String>;
pub type Reply<'a> = Pin<Box<dyn Future<Output = Told<Answer>> + Send + 'a>>;

/// The program that has the library open. Tests put something in between.
pub trait Host: Send + Sync {
    fn ask(&self, ask: Ask) -> Reply<'_>;
}

impl Host for Library {
    fn ask(&self, ask: Ask) -> Reply<'_> {
        Box::pin(Library::ask(self, ask))
    }
}

pub struct Shop {
    pub paths: ProjectPaths,
    pub catalog: Catalog,
    pub presets: Vec<Preset>,
    pub folders: Folders,
    pub works: Works,
    pub templates: Templates,
    host: Arc<dyn Host>,
}

/// Runs slow work with files on a thread where it holds nothing up.
pub async fn slowly<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Told<T> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|_| "Something went wrong inside localpipe. Try it once more.".to_owned())
}

fn confused<T>(answer: &Answer) -> Told<T> {
    tracing::error!("unexpected answer: {answer:?}");
    Err("The answer of localpipe made no sense. Its app may be of another version.".into())
}

impl Shop {
    pub fn new(paths: ProjectPaths, folders: Folders, host: Arc<dyn Host>) -> anyhow::Result<Self> {
        let catalog = Catalog::load(&paths.catalog_file())?;
        let templates = Templates::load(&paths.workflows())?;
        let presets = Preset::load_all(&paths.presets_file())?;
        Ok(Self { paths, catalog, presets, folders, works: Works::default(), templates, host })
    }

    pub async fn ask(&self, ask: Ask) -> Told<Answer> {
        self.host.ask(ask).await
    }

    pub async fn stock(&self) -> Told<Overview> {
        match self.ask(Ask::Overview).await? {
            Answer::Overview(stock) => Ok(stock),
            other => confused(&other),
        }
    }

    pub async fn submit(&self, specs: Vec<lp_core::JobSpec>) -> Told<Vec<JobId>> {
        match self.ask(Ask::Submit(specs)).await? {
            Answer::Submitted(ids) => Ok(ids),
            other => confused(&other),
        }
    }

    pub async fn look(&self, ask: Ask) -> Told<Vec<lp_core::agent::Seen>> {
        match self.ask(ask).await? {
            Answer::Jobs(seen) => Ok(seen),
            other => confused(&other),
        }
    }

    /// A finished result.
    pub async fn result(&self, id: JobId) -> Told<Job> {
        let seen = self.look(Ask::Look(vec![id])).await?.into_iter().next();
        let Some(seen) = seen else {
            return Err(format!("There is no result {id}. `list_results` shows those there are."));
        };
        match seen.job.status {
            _ if is_kept(&seen.job) => Ok(seen.job),
            JobStatus::Queued | JobStatus::Running => {
                Err(format!("Result {id} is not finished yet. Use `wait` with its work."))
            }
            _ => Err(format!("{id} was not finished, so there is no result to use.")),
        }
    }

    pub fn known<'a>(&'a self, stock: &'a Overview) -> Known<'a> {
        Known { presets: &self.presets, addons: &stock.addons }
    }

    // --- What is installed ---

    /// The model for pictures behind a word from an agent.
    pub fn base(&self, word: &str, stock: &Overview) -> Told<Base> {
        let plain = word.trim().to_lowercase().replace(['-', ' ', '.'], "_");
        let known = [("z_image", Base::ZImage), ("qwen", Base::Qwen), ("flux", Base::Flux)];
        if let Some((_, base)) = known.into_iter().find(|(name, _)| plain.starts_with(name)) {
            return Ok(base);
        }
        let checkpoints = self.checkpoints(stock);
        let is_meant = |file: &&String| **file == word.trim();
        if let Some(file) = checkpoints.iter().find(is_meant) {
            return Ok(Base::Checkpoint(file.clone()));
        }
        let mut names = vec!["z_image".to_owned(), "qwen_image".into(), "flux".into()];
        names.extend(checkpoints);
        Err(format!("There is no picture model {word}. Use one of: {}.", names.join(", ")))
    }

    /// Checkpoints that are installed and that localpipe can use.
    pub fn checkpoints(&self, stock: &Overview) -> Vec<String> {
        let fits = |family: &Option<Family>| family.as_ref().is_some_and(Family::is_sdxl);
        let of_user = stock.addons.iter().filter(|addon| addon.kind == AddonKind::Checkpoint);
        let mut files: Vec<String> =
            of_user.filter(|addon| fits(&addon.family)).map(|addon| addon.file.clone()).collect();
        for model in self.catalog.models.iter().filter(|model| fits(&model.family)) {
            if !stock.models.contains(&model.id) {
                continue;
            }
            for file in &model.files {
                let file = file.dest.strip_prefix(AddonKind::Checkpoint.folder());
                let file = file.map(|file| file.to_string_lossy().into_owned());
                files.extend(file.ok().filter(|file| !files.contains(file)));
            }
        }
        files
    }

    /// The usual model, or another one if only that is installed.
    pub fn usual_base(&self, stock: &Overview) -> Base {
        let wanted = [Base::ZImage, Base::Flux, Base::Qwen];
        wanted.into_iter().find(|base| self.has(base, stock)).unwrap_or(Base::ZImage)
    }

    /// The model that edits with words, chosen as on the page.
    pub fn editor(&self, stock: &Overview) -> Base {
        if self.has(&Base::Flux, stock) { Base::Flux } else { Base::Qwen }
    }

    pub fn has(&self, base: &Base, stock: &Overview) -> bool {
        let workflow = match base {
            Base::ZImage => "text_to_image",
            Base::Qwen => "text_to_image_qwen",
            Base::Flux => "text_to_image_flux",
            Base::Checkpoint(file) => return self.checkpoints(stock).contains(file),
        };
        self.missing(&[workflow], stock).is_empty()
    }

    fn missing(&self, workflows: &[&str], stock: &Overview) -> Vec<&Model> {
        let mut missing: Vec<&Model> = Vec::new();
        for id in workflows.iter().flat_map(|workflow| self.templates.models(workflow)) {
            let model = self.catalog.get(id).filter(|_| !stock.models.contains(id));
            missing.extend(model.filter(|model| missing.iter().all(|known| known.id != model.id)));
        }
        missing
    }

    /// Refuses before anything is made if the engine could not do all of these.
    pub fn need_engine(&self, workflows: &[&str], stock: &Overview) -> Told<()> {
        if !stock.engine_installed {
            return Err("The engine of localpipe is not installed yet, and only the user can \
                        install it: open localpipe and press \"Install the engine\"."
                .into());
        }
        if let Some(problem) = &stock.engine_problem {
            return Err(format!("The engine of localpipe does not run: {problem}"));
        }
        let missing = self.missing(workflows, stock);
        if missing.is_empty() {
            return Ok(());
        }
        let names: Vec<String> = missing
            .iter()
            .map(|model| format!("{} ({})", model.name, format::bytes(model.total_size())))
            .collect();
        Err(format!(
            "A model is missing: {}. Only the user can download it, on the Models page of \
             localpipe. `overview` shows what is installed.",
            names.join(", ")
        ))
    }

    pub fn need_tools(&self, stock: &Overview) -> Told<()> {
        if stock.tools_installed {
            return Ok(());
        }
        Err("The tools for 3D models and materials are missing, and only the user can install \
             them: open the 3D page of localpipe and press \"Run the setup again\"."
            .into())
    }

    // --- Pictures ---

    /// A picture without transparency, ready to start from.
    pub async fn picture(&self, picture: &Picture) -> Told<Source> {
        let file = match picture {
            Picture::File(path) => self.folders.file(path)?,
            Picture::Result(id) => {
                let job = self.result(*id).await?;
                let is_picture = matches!(what(&job), Some(What::Picture | What::CutOut))
                    || word(&job) == Some("texture");
                let Some(file) = file_of(&job).filter(|_| is_picture) else {
                    let is = word(&job).unwrap_or("something else");
                    return Err(format!("Result {id} is a {is}, but a picture is needed here."));
                };
                let path = self.paths.library().join(file);
                if what(&job) != Some(What::CutOut) {
                    return measure(file, &path).await;
                }
                path
            }
        };
        let paths = self.paths.clone();
        slowly(move || effects::import::picture(&file, &paths)).await?
    }
}

async fn measure(file: &Path, path: &Path) -> Told<Source> {
    let path = path.to_owned();
    let size = slowly(move || image::image_dimensions(&path)).await?.map_err(|_| {
        "The file of this result is missing. Its user may have moved or deleted it.".to_owned()
    })?;
    let path = file.to_string_lossy().into_owned();
    Ok(Source { path, size: Measured::Known(size.0, size.1) })
}
