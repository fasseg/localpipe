//! What can be read from the Materials page and the jobs together.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use lp_core::material::{FINISH, STEEPEST, output};
use lp_core::{Job, JobId, JobSpec, JobStatus, ParamValue};
use lp_viewport::View;

use super::item::{Chain, Item, Kind, made_from};
use super::kit::{ALL_PIECES, SAMPLE};
use super::{Map, Solid, Step, Tab, kit};
use crate::state::State;
use crate::state::export::ExportState;
use crate::state::made::step;
use crate::state::studio::models::Slot;
use crate::state::studio::{BATCH, ModelNext};

/// Why the main button of a step cannot be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    NoWords,
    NoPhoto,
    Opening,
    PhotoMissing,
    /// Models of this workflow have to be downloaded.
    Models(&'static str),
    Working,
    NoTexture,
    NoMaps,
    Size,
    Tools,
    NoMaterial,
    /// No material is chosen for the walls.
    NoWalls,
    /// The files of a chosen material are incomplete.
    Damaged,
    Grid,
    Height,
    Thickness,
    Steep,
    NoPieces,
    NotBuilt,
    NoFolder,
    Exporting,
}

pub(super) fn is_active(job: &&Job) -> bool {
    !job.status.is_finished()
}

pub(super) fn is_same_batch(first: &Job, job: &Job) -> bool {
    let same = |name: &str| first.spec.params.get(name) == job.spec.params.get(name);
    job.spec.workflow == first.spec.workflow
        && job.status != JobStatus::Cancelled
        && ["prompt", "image", "tile_y"].into_iter().all(same)
}

impl State {
    /// Textures of the same description, in the order in which they were asked for.
    pub fn textures(&self) -> Vec<&Job> {
        let Some(first) = self.materials.batch.and_then(|id| self.jobs.get(id)) else {
            return Vec::new();
        };
        let mut batch: Vec<&Job> =
            self.jobs.iter().filter(|job| is_same_batch(first, job)).collect();
        batch.sort_unstable_by_key(|job| job.id);
        let hidden = batch.len().saturating_sub(BATCH);
        batch.split_off(hidden)
    }

    /// The texture on the page, relative to the library. It is known even if it was deleted.
    pub fn texture_file(&self) -> Option<String> {
        let page = &self.materials;
        if let Some(file) = self.model_file(page.texture) {
            return Some(file);
        }
        let maps = page.maps.and_then(|id| self.jobs.get(id))?;
        Item::of(maps)?.input().map(str::to_owned)
    }

    /// Whether the texture on the page repeats only sideways.
    pub fn is_sideways(&self) -> bool {
        let page = &self.materials;
        let job = page.texture.or(page.maps).and_then(|id| self.jobs.get(id));
        job.and_then(Item::of).is_some_and(|item| item.is_sideways())
    }

    /// The newest job of a step for what is on the page.
    pub fn material_job(&self, step: Step) -> Option<&Job> {
        match step {
            Step::Texture => self.textures().into_iter().find(is_active),
            Step::Maps => made_from(&self.jobs, Kind::Maps, &self.texture_file()?).next(),
            Step::Finish => {
                let maps = self.model_file(self.materials.maps)?;
                made_from(&self.jobs, Kind::Material, &maps).next()
            }
            Step::Export => None,
        }
    }

    pub fn material_working(&self, step: Step) -> Option<&Job> {
        self.material_job(step).filter(is_active)
    }

    /// The set of pieces that is being built.
    pub fn kit_working(&self) -> Option<&Job> {
        self.kit_job().filter(is_active)
    }

    fn kit_job(&self) -> Option<&Job> {
        self.jobs.iter().find(|job| Item::of(job).is_some_and(|item| item.kind == Kind::Pieces))
    }

    /// The job whose progress is shown: that of the open step, otherwise any other one.
    pub fn material_progress(&self) -> Option<&Job> {
        if self.materials.tab == Tab::Pieces {
            return self.kit_working();
        }
        let others = Step::ALL.into_iter().rev();
        let mut steps = std::iter::once(self.materials.step).chain(others);
        steps.find_map(|step| self.material_working(step))
    }

    /// The last attempt in the open step went wrong, and the user has not looked away yet.
    pub fn material_failure(&self) -> Option<&Job> {
        let page = &self.materials;
        let failed = |job: &&Job| matches!(job.status, JobStatus::Failed | JobStatus::Interrupted);
        let (job, follow, dismissed) = match page.tab {
            // Textures show their problems in their own tiles.
            Tab::Material if page.step == Step::Texture => return None,
            Tab::Material => {
                let waiting = &page.waiting;
                (self.material_job(page.step), waiting.follow, waiting.dismissed)
            }
            Tab::Pieces => {
                let job = self.kit_job().filter(|_| page.kit_step == kit::Step::Pieces);
                (job, page.kit_waiting.follow, page.kit_waiting.dismissed)
            }
        };
        job.filter(failed).filter(|job| follow && dismissed != Some(job.id))
    }

    /// Whether there is anything to do in a step.
    pub fn material_reached(&self, step: Step) -> bool {
        let page = &self.materials;
        match step {
            Step::Texture => true,
            Step::Maps => page.texture.is_some() || page.maps.is_some(),
            Step::Finish => page.maps.is_some() || page.material.is_some(),
            Step::Export => page.material.is_some(),
        }
    }

    pub fn kit_reached(&self, step: kit::Step) -> bool {
        match step {
            kit::Step::Cover => true,
            kit::Step::Pieces => {
                self.materials.kit.walls.is_some() || self.materials.built.is_some()
            }
            kit::Step::Export => self.materials.built.is_some(),
        }
    }

    pub fn materials_blocked(&self) -> Option<Blocked> {
        let page = &self.materials;
        match page.tab {
            Tab::Material => self.material_blocked(),
            Tab::Pieces => self.kit_blocked(),
        }
    }

    fn material_blocked(&self) -> Option<Blocked> {
        let page = &self.materials;
        let starting = page.waiting.starting == Some(page.step);
        // More textures may wait behind the others.
        if starting || (page.step != Step::Texture && self.material_working(page.step).is_some()) {
            return Some(Blocked::Working);
        }
        match page.step {
            Step::Texture if page.importing => Some(Blocked::Opening),
            Step::Texture => {
                self.models_lacking(page.form.workflow()).or_else(|| page.form.blocked())
            }
            Step::Maps => {
                if self.maps_next() != ModelNext::Make {
                    return None;
                }
                if page.texture.is_none() {
                    return Some(Blocked::NoTexture);
                }
                self.models_lacking(page.detail.workflow())
            }
            Step::Finish => {
                if self.finish_next() != ModelNext::Make {
                    return None;
                }
                if page.maps.is_none() {
                    return Some(Blocked::NoMaps);
                }
                if !self.tools {
                    return Some(Blocked::Tools);
                }
                page.finish.metres().is_none().then_some(Blocked::Size)
            }
            Step::Export => {
                if page.material.is_none() {
                    Some(Blocked::NoMaterial)
                } else {
                    self.cannot_export()
                }
            }
        }
    }

    fn cannot_export(&self) -> Option<Blocked> {
        match () {
            () if !self.tools => Some(Blocked::Tools),
            () if self.export_state() == Some(&ExportState::Working) => Some(Blocked::Exporting),
            () => self.export_folder().is_none().then_some(Blocked::NoFolder),
        }
    }

    fn kit_blocked(&self) -> Option<Blocked> {
        let page = &self.materials;
        let kit = &page.kit;
        match page.kit_step {
            kit::Step::Cover => kit.walls.is_none().then_some(Blocked::NoWalls),
            kit::Step::Pieces => {
                if self.kit_working().is_some() || page.kit_waiting.starting.is_some() {
                    return Some(Blocked::Working);
                }
                if self.kit_next() != ModelNext::Make {
                    return None;
                }
                match () {
                    () if kit.walls.is_none() => Some(Blocked::NoWalls),
                    () if !self.tools => Some(Blocked::Tools),
                    () if kit.grid().is_none() => Some(Blocked::Grid),
                    () if kit.height().is_none() => Some(Blocked::Height),
                    () if kit.thickness().is_none() => Some(Blocked::Thickness),
                    () if kit.pieces.is_empty() => Some(Blocked::NoPieces),
                    () if kit.grid().and_then(|grid| kit.slope(grid)) > Some(STEEPEST) => {
                        Some(Blocked::Steep)
                    }
                    () => self.kit_params().is_none().then_some(Blocked::Damaged),
                }
            }
            kit::Step::Export => {
                if page.built.is_none() {
                    Some(Blocked::NotBuilt)
                } else {
                    self.cannot_export()
                }
            }
        }
    }

    fn models_lacking(&self, workflow: &'static str) -> Option<Blocked> {
        let missing = self.missing(self.templates.models(workflow)).next().is_some();
        missing.then_some(Blocked::Models(workflow))
    }

    /// The workflow that the open step runs on the graphics card.
    pub(in crate::state) fn material_workflow(&self) -> Option<&'static str> {
        let page = &self.materials;
        match (page.tab, page.step) {
            (Tab::Material, Step::Texture) => Some(page.form.workflow()),
            (Tab::Material, Step::Maps) => Some(page.detail.workflow()),
            _ => None,
        }
    }

    // --- What the main button does ---

    pub(super) fn maps_params(&self) -> Option<BTreeMap<String, ParamValue>> {
        let texture = self.materials.texture.and_then(|id| self.jobs.get(id))?;
        self.materials.detail.params(texture)
    }

    pub fn maps_next(&self) -> ModelNext {
        let page = &self.materials;
        let Some(file) = self.model_file(page.texture) else {
            return if page.maps.is_some() { ModelNext::Continue } else { ModelNext::Make };
        };
        let made = made_from(&self.jobs, Kind::Maps, &file);
        self.same_work(page.maps, made, page.detail.workflow(), self.maps_params())
    }

    pub(super) fn finish_params(&self) -> Option<BTreeMap<String, ParamValue>> {
        self.materials.finish.params(self.materials.maps.and_then(|id| self.jobs.get(id))?)
    }

    pub fn finish_next(&self) -> ModelNext {
        let page = &self.materials;
        let Some(file) = self.model_file(page.maps) else {
            return if page.material.is_some() { ModelNext::Continue } else { ModelNext::Make };
        };
        let made = made_from(&self.jobs, Kind::Material, &file);
        self.same_work(page.material, made, FINISH, self.finish_params())
    }

    pub(super) fn kit_params(&self) -> Option<BTreeMap<String, ParamValue>> {
        let kit = &self.materials.kit;
        let walls = kit.walls.and_then(|id| self.jobs.get(id))?;
        kit.params(walls, kit.floors.and_then(|id| self.jobs.get(id)))
    }

    pub fn kit_next(&self) -> ModelNext {
        let page = &self.materials;
        if page.kit.walls.is_none() && page.built.is_some() {
            return ModelNext::Continue;
        }
        let made = self.kits().filter(|job| job.status == JobStatus::Succeeded);
        self.same_work(page.built, made, lp_core::material::PIECES, self.kit_params())
    }

    /// Whether `current` or another finished job has been made with exactly these settings.
    fn same_work<'a>(
        &self,
        current: Option<JobId>,
        mut made: impl Iterator<Item = &'a Job>,
        workflow: &str,
        params: Option<BTreeMap<String, ParamValue>>,
    ) -> ModelNext {
        let Some(params) = params else { return ModelNext::Make };
        let is_same = |job: &Job| {
            job.status == JobStatus::Succeeded
                && job.spec.workflow == workflow
                && job.spec.params == params
        };
        if current.and_then(|id| self.jobs.get(id)).is_some_and(is_same) {
            return ModelNext::Continue;
        }
        made.find(|job| is_same(job)).map_or(ModelNext::Make, |job| ModelNext::Show(job.id))
    }

    /// A job for the material on the page. It carries what it is called and what kind it is.
    pub(super) fn material_spec(
        &self,
        workflow: &str,
        title: &str,
        params: BTreeMap<String, ParamValue>,
    ) -> JobSpec {
        let page = &self.materials;
        let origin = page.texture.or(page.maps).and_then(|id| self.jobs.get(id));
        let title = if title.trim().is_empty() { "Material" } else { title.trim() };
        let preset = origin.and_then(|job| job.spec.preset.clone());
        step(workflow, title, params, page.prompt.clone(), preset)
    }

    // --- The stage ---

    fn surface(&self, id: Option<JobId>) -> Option<Solid> {
        let job = self.jobs.get(id?)?;
        let surface = self.surface_of(job)?;
        let size = match Item::of(job)?.kind {
            Kind::Material => Item::of(job)?.number("size"),
            _ => Some(self.materials.finish.shown),
        };
        Some(Solid::Surface(surface, size.unwrap_or(1.0) as f32))
    }

    /// One of the two models with building pieces.
    fn built(&self, apart: bool) -> Option<Solid> {
        let job = self.materials.built.and_then(|id| self.jobs.get(id))?;
        let file = output(job, if apart { ALL_PIECES } else { SAMPLE })?;
        Some(Solid::Pieces(self.absolute(file)))
    }

    /// What the stage should show in 3D.
    pub fn stage_solid(&self) -> Option<Solid> {
        let page = &self.materials;
        match page.tab {
            Tab::Material => match page.step {
                Step::Texture => None,
                Step::Maps | Step::Finish => {
                    self.surface(page.maps).or_else(|| self.surface(page.material))
                }
                Step::Export => self.surface(page.material),
            },
            Tab::Pieces if page.kit_step == kit::Step::Cover => self.surface(page.kit.walls),
            Tab::Pieces => self.built(page.apart).or_else(|| self.surface(page.kit.walls)),
        }
    }

    /// What is likely to be looked at next.
    pub(super) fn next_solids(&self) -> Vec<Solid> {
        let page = &self.materials;
        match page.tab {
            Tab::Material => self.surface(page.material).into_iter().collect(),
            Tab::Pieces => self.built(!page.apart).into_iter().collect(),
        }
    }

    /// The model to draw, and whether it is the one that was asked for.
    pub fn stage_surface(&self) -> Option<(&lp_viewport::Model, bool)> {
        let page = &self.materials;
        let shown = self.stage_solid().and_then(|solid| page.solids.ready(&solid));
        let last = || page.last_drawn.as_ref().and_then(|solid| page.solids.ready(solid));
        shown.map(|model| (model, true)).or_else(|| last().map(|model| (model, false)))
    }

    pub fn stage_problem(&self) -> Option<&str> {
        match self.materials.solids.get(&self.stage_solid()?) {
            Some(Slot::Failed(reason)) => Some(reason),
            _ => None,
        }
    }

    /// How the stage shows it. Settings that are not saved yet are applied on the way.
    pub fn stage_view(&self) -> View {
        let page = &self.materials;
        let mut view = page.seen().view;
        if let Some(Solid::Surface(surface, _)) = self.stage_solid() {
            let measured = matches!(surface.rest, super::item::Rest::Measured { .. });
            view.look = measured.then(|| page.finish.look());
            if page.tab == Tab::Pieces {
                view.level = lp_viewport::Body::Block.level();
            }
        }
        view
    }

    /// A single map of the material on the stage. The finished one has some of them packed into
    /// one picture, so those come from the job before it.
    pub fn map_file(&self, map: Map) -> Option<PathBuf> {
        let page = &self.materials;
        let of = |id: Option<JobId>| {
            output(self.jobs.get(id?)?, map.file()).map(|file| self.absolute(file))
        };
        if page.step == Step::Export {
            of(page.material).or_else(|| of(page.maps))
        } else {
            of(page.maps).or_else(|| of(page.material))
        }
    }

    /// The flat picture on the stage: a map, or the texture as long as there are none.
    pub fn stage_picture(&self) -> Option<PathBuf> {
        let page = &self.materials;
        if page.tab == Tab::Pieces || page.step == Step::Texture {
            return None;
        }
        match page.alone {
            Some(map) if self.stage_solid().is_some() => self.map_file(map),
            _ if self.stage_solid().is_some() => None,
            _ => self.model_file(page.texture).map(|file| self.absolute(file)),
        }
    }

    // --- Lists ---

    /// Running and finished work on materials for the strip, newest first. What has been continued
    /// is left out, because it comes back with the result.
    pub fn material_ends(&self) -> Vec<&Job> {
        let items = || {
            self.jobs.iter().filter_map(Item::of).filter(|item| {
                item.kind != Kind::Pieces
                    && matches!(
                        item.job.status,
                        JobStatus::Running | JobStatus::Queued | JobStatus::Succeeded
                    )
            })
        };
        let continued: HashSet<&str> = items()
            .filter(|item| item.kind != Kind::Texture && item.job.status == JobStatus::Succeeded)
            .filter_map(|item| item.input())
            .collect();
        let is_end = |item: &Item<'_>| {
            let file = crate::state::made::file_of(item.job).map(|file| file.to_string_lossy());
            file.is_none_or(|file| !continued.contains(&*file))
        };
        items().filter(is_end).map(|item| item.job).collect()
    }

    /// Running and finished sets of pieces, newest first.
    pub fn kits(&self) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(|job| {
            Item::of(job).is_some_and(|item| item.kind == Kind::Pieces)
                && !matches!(
                    job.status,
                    JobStatus::Failed | JobStatus::Cancelled | JobStatus::Interrupted
                )
        })
    }

    /// Finished materials, newest first.
    pub fn finished_materials(&self) -> impl Iterator<Item = &Job> {
        self.jobs.kept().filter(|job| Item::of(job).is_some_and(|item| item.kind == Kind::Material))
    }

    /// The job on the page that the strip marks.
    pub fn material_on_page(&self) -> Option<&Job> {
        let page = &self.materials;
        let id = match page.tab {
            Tab::Material => page.material.or(page.maps).or(page.texture),
            Tab::Pieces => page.built,
        };
        self.jobs.get(id?)
    }

    pub(super) fn chain_of(&self, job: &Job) -> Chain {
        Chain::of(job, &self.jobs)
    }
}
