//! How the Materials page changes: what the user does, and what finished jobs lead to.

use std::path::PathBuf;

use lp_core::api::{Command, NoticeLevel};
use lp_core::material::FINISH;
use lp_core::{Job, JobId, JobStatus};
use lp_viewport::{Body, Camera};

use super::finish::Finish;
use super::item::{Item, Kind, newest_done};
use super::query::is_active;
use super::texture::{self, From};
use super::{Detail, Message, Step, Tab, Waiting, kit};
use crate::state::made::{Made, is_kept};
use crate::state::studio::{ModelNext, STEP_HEIGHT};
use crate::state::{Effect, List, Page, State, result_source};

impl State {
    pub(in crate::state) fn update_materials(
        &mut self,
        message: Message,
        effects: &mut Vec<Effect>,
    ) {
        let page = &mut self.materials;
        match message {
            Message::Tab(tab) => {
                page.tab = tab;
                self.zoom = Default::default();
                self.scroll_to_step(effects);
            }
            Message::Show(step) => {
                if self.material_reached(step) {
                    self.show_material_step(step, effects);
                }
            }
            Message::New => {
                match page.tab {
                    Tab::Material => page.clear(),
                    Tab::Pieces => page.clear_kit(),
                }
                (page.step, page.kit_step) = match page.tab {
                    Tab::Material => (Step::Texture, page.kit_step),
                    Tab::Pieces => (page.step, kit::Step::Cover),
                };
                self.scroll_to_step(effects);
            }
            Message::Open(id) => self.open_in_materials(id, effects),
            Message::Next => self.materials_next(effects),
            Message::Dismiss(id) => match page.tab {
                Tab::Material => page.waiting.dismissed = Some(id),
                Tab::Pieces => page.kit_waiting.dismissed = Some(id),
            },

            Message::Texture(message) => page.form.update(message),
            Message::PickFile => effects.push(Effect::PickPhoto),
            Message::ImportPath => {
                if let Some(path) = self.typed_path() {
                    self.import_photo(path, effects);
                }
            }
            Message::Import(path) => self.import_photo(path, effects),
            Message::Imported(result) => {
                page.importing = false;
                match result {
                    Ok(source) => {
                        page.form.photo = Some(source);
                        page.batch = None;
                    }
                    Err(problem) => self.notify(NoticeLevel::Error, problem),
                }
            }
            Message::TakePicture(id) => self.take_photo(id, effects),
            Message::CancelTextures => {
                let batch = self.textures();
                let active = batch.iter().filter(|job| is_active(job));
                effects.extend(active.map(|job| Effect::Send(Command::Cancel(job.id))));
            }
            Message::Pick(id) => self.pick_texture(id, effects),
            Message::Detail(detail) => page.detail = detail,
            Message::SmallerMaps(id) => self.smaller_maps(id, effects),
            Message::Finish(message) => page.finish.update(message),

            Message::ShowKit(step) => {
                if self.kit_reached(step) {
                    self.materials.kit_step = step;
                    self.scroll_to_step(effects);
                }
            }
            Message::Kit(message) => page.kit.update(message),
            Message::Cover(part, material) => self.cover_with(part, material),
            Message::Apart(apart) => page.apart = apart,

            Message::Alone(map) => {
                page.alone = map;
                self.zoom = Default::default();
            }
            Message::Repeated(repeated) => {
                page.once = !repeated;
                self.zoom = Default::default();
            }
            Message::Body(body) => {
                page.alone = None;
                // The flat ground needs a view of its own.
                if (page.body() == Body::Ground) != (body == Body::Ground) {
                    page.looking.camera = Camera::at_body(body);
                }
                page.looking.view.level = body.level();
            }
            Message::Camera(camera) => page.seen_mut().camera = camera,
            Message::From3d(side) => {
                let seen = page.seen_mut();
                seen.camera = seen.camera.looking_from(side);
            }
            Message::Fit => {
                let seen = page.seen_mut();
                seen.camera = seen.camera.fitted();
            }
            Message::View(view) => page.seen_mut().view = view,
            Message::Loaded(solid, result) => page.solids.loaded(&solid, result),
            Message::Reload => {
                if let Some(solid) = self.stage_solid() {
                    self.materials.solids.forget(&solid);
                }
            }
        }
    }

    pub(super) fn scroll_to_step(&self, effects: &mut Vec<Effect>) {
        let page = &self.materials;
        let index = match page.tab {
            Tab::Material => page.step as usize,
            Tab::Pieces => page.kit_step as usize,
        };
        effects.push(Effect::ScrollTo(List::MaterialSteps, index as f32 * STEP_HEIGHT));
    }

    pub(super) fn show_material_step(&mut self, step: Step, effects: &mut Vec<Effect>) {
        (self.materials.tab, self.materials.step) = (Tab::Material, step);
        self.zoom = Default::default();
        self.scroll_to_step(effects);
    }

    fn materials_next(&mut self, effects: &mut Vec<Effect>) {
        let page = &self.materials;
        let exports = match page.tab {
            Tab::Material => page.step == Step::Export,
            Tab::Pieces => page.kit_step == kit::Step::Export,
        };
        if exports && self.export_folder().is_none() {
            effects.push(Effect::PickFolder(None));
            return;
        }
        if self.materials_blocked().is_some() {
            return;
        }
        match self.materials.tab {
            _ if exports => self.export(false, effects),
            Tab::Pieces => self.kit_forward(effects),
            Tab::Material => self.material_forward(effects),
        }
    }

    fn material_forward(&mut self, effects: &mut Vec<Effect>) {
        match self.materials.step {
            Step::Texture => {
                let specs = self.materials.form.specs();
                self.materials.waiting =
                    Waiting { starting: Some(Step::Texture), ..Waiting::default() };
                self.queue(specs, effects);
            }
            Step::Maps => match self.maps_next() {
                ModelNext::Continue => self.show_material_step(Step::Finish, effects),
                ModelNext::Show(id) => self.open_in_materials(id, effects),
                ModelNext::Make => self.make_maps(effects),
            },
            Step::Finish => match self.finish_next() {
                ModelNext::Continue => self.show_material_step(Step::Export, effects),
                ModelNext::Show(id) => self.open_in_materials(id, effects),
                ModelNext::Make => {
                    let Some(params) = self.finish_params() else { return };
                    self.materials.finish.update(super::finish::Message::ShowSize);
                    let name = self.materials.finish.name.clone();
                    self.start_material(Step::Finish, FINISH, &name, params, effects);
                }
            },
            Step::Export => {}
        }
    }

    fn make_maps(&mut self, effects: &mut Vec<Effect>) {
        let Some(params) = self.maps_params() else { return };
        let title = self.materials.title.clone();
        let workflow = self.materials.detail.workflow();
        self.start_material(Step::Maps, workflow, &title, params, effects);
    }

    fn start_material(
        &mut self,
        step: Step,
        workflow: &str,
        title: &str,
        params: std::collections::BTreeMap<String, lp_core::ParamValue>,
        effects: &mut Vec<Effect>,
    ) {
        let spec = self.material_spec(workflow, title, params);
        self.materials.waiting = Waiting { starting: Some(step), ..Waiting::default() };
        self.queue(vec![spec], effects);
    }

    fn smaller_maps(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        self.go(Page::Materials, effects);
        self.open_in_materials(id, effects);
        self.materials.detail = Detail::Single;
        self.show_material_step(Step::Maps, effects);
        if self.maps_next() == ModelNext::Make && self.materials_blocked().is_none() {
            self.make_maps(effects);
        } else {
            self.materials.waiting.dismissed = Some(id);
        }
    }

    // --- The first step ---

    pub(in crate::state) fn import_photo(&mut self, path: PathBuf, effects: &mut Vec<Effect>) {
        self.materials.importing = true;
        self.materials.form.from = From::Photo;
        self.show_material_step(Step::Texture, effects);
        effects.push(Effect::ImportPhoto(path));
    }

    /// Starts from the picture of an earlier job, with its description.
    pub(in crate::state) fn take_photo(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        let Some(job) = self.jobs.get(id).filter(|job| is_kept(job)) else { return };
        let (Some(source), Some(made)) = (result_source(job), Made::of(job)) else { return };
        let page = &mut self.materials;
        page.form.set_words(made.prompt());
        (page.form.from, page.form.photo, page.batch) = (From::Photo, Some(source), None);
        self.show_material_step(Step::Texture, effects);
    }

    fn pick_texture(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        let is_done = |job: &&Job| is_kept(job);
        if self.jobs.get(id).filter(is_done).is_none() {
            return;
        }
        if self.materials.texture == Some(id) {
            self.show_material_step(Step::Maps, effects);
        } else {
            self.open_in_materials(id, effects);
        }
    }

    // --- Opening something older ---

    pub(in crate::state) fn open_in_materials(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        let Some(job) = self.jobs.get(id).cloned() else { return };
        let Some(item) = Item::of(&job) else { return };
        if item.kind == Kind::Pieces {
            self.open_kit(&job, effects);
            return;
        }
        let done = job.status == JobStatus::Succeeded;
        if item.kind == Kind::Texture && !done {
            self.materials.clear();
            self.describe_texture(&job, effects);
            self.show_material_step(Step::Texture, effects);
            return;
        }

        let chain = self.chain_of(&job);
        let page = &mut self.materials;
        let is_same = chain.texture.is_some() && chain.texture == page.texture
            || chain.texture.is_none() && chain.maps.is_some() && chain.maps == page.maps;
        if !is_same {
            page.clear();
            page.kind = texture::Kind::of_job(&job);
            page.prompt = job.spec.written_prompt.clone();
            if let Some(texture) = chain.texture.and_then(|id| self.jobs.get(id)).cloned() {
                self.describe_texture(&texture, effects);
                self.materials.title = texture.spec.title;
            } else {
                self.materials.title = job.spec.title.clone();
            }
        }
        // What was made from it before comes back too.
        self.materials.texture = chain.texture;
        self.materials.maps = chain.maps;
        if self.materials.maps.is_none()
            && let Some(file) = self.texture_file().or_else(|| {
                let input = item.input().filter(|_| item.kind == Kind::Maps);
                input.map(str::to_owned)
            })
        {
            self.materials.maps = newest_done(&self.jobs, Kind::Maps, &file).map(|job| job.id);
        }
        let newest = self
            .model_file(self.materials.maps)
            .and_then(|file| newest_done(&self.jobs, Kind::Material, &file));
        self.materials.material = chain.material.or(newest.map(|job| job.id));

        let own = self.jobs.get(id).and_then(Item::of);
        let maps = self.materials.maps.and_then(|id| self.jobs.get(id)).and_then(Item::of);
        let detail = own.filter(|item| item.kind == Kind::Maps).or(maps);
        if let Some(detail) = detail.map(|item| item.detail()) {
            self.materials.detail = detail;
        }
        let material = self.materials.material.and_then(|id| self.jobs.get(id));
        let settings = Some(&job).filter(|_| item.kind == Kind::Material).or(material);
        if let Some(job) = settings {
            self.materials.finish = Finish::from_job(job);
        } else if !is_same {
            // Another version of the same texture keeps its size and name.
            self.materials.finish = Finish::usual(self.materials.kind, &self.materials.title);
        }
        // Whoever looks at an older version does not want to be led away from it.
        let follow = !done || item.kind == Kind::Texture;
        self.materials.waiting = Waiting { follow, ..Waiting::default() };

        let step = match item.kind {
            Kind::Texture => Step::Maps,
            Kind::Maps if done => Step::Finish,
            Kind::Maps => Step::Maps,
            Kind::Material | Kind::Pieces => Step::Finish,
        };
        self.show_material_step(step, effects);
    }

    /// Fills the first step with what led to this texture.
    fn describe_texture(&mut self, job: &Job, effects: &mut Vec<Effect>) {
        let page = &mut self.materials;
        page.form.reuse(job);
        page.batch = Some(job.id);
        (page.kind, page.prompt) = (page.form.kind, job.spec.written_prompt.clone());
        let photo = page.form.photo.as_ref().map(|photo| photo.path.clone());
        effects.extend(photo.map(Effect::Measure));
    }

    /// Continues with the newest work after the start of the app.
    pub(in crate::state) fn restore_materials(&mut self, effects: &mut Vec<Effect>) {
        let newest = |pieces: bool| {
            let jobs = self.jobs.iter().filter(|job| job.status != JobStatus::Cancelled);
            let items = jobs.filter_map(Item::of);
            let fitting = items.filter(|item| (item.kind == Kind::Pieces) == pieces);
            fitting.map(|item| item.job.id).max()
        };
        // The newest one is opened last, so that its side of the page is shown.
        let mut newest: Vec<JobId> = [newest(true), newest(false)].into_iter().flatten().collect();
        newest.sort_unstable();
        for id in newest {
            self.open_in_materials(id, effects);
        }
    }

    // --- What the backend reports ---

    /// Call for every job that was added or has changed. `added` if it was not known before, and
    /// `finished` if it has just succeeded.
    pub(in crate::state) fn materials_job_changed(
        &mut self,
        id: JobId,
        added: bool,
        finished: bool,
        effects: &mut Vec<Effect>,
    ) {
        let Some(job) = self.jobs.get(id).cloned() else { return };
        let Some(item) = Item::of(&job) else { return };
        let step = match item.kind {
            Kind::Texture => Step::Texture,
            Kind::Maps => Step::Maps,
            Kind::Material => Step::Finish,
            Kind::Pieces => return self.kit_job_changed(&job, added, finished),
        };
        let is_expected =
            step == Step::Texture || self.material_job(step).is_some_and(|newest| newest.id == id);
        if added && is_expected && self.materials.waiting.starting == Some(step) {
            self.materials.waiting.starting = None;
            if step == Step::Texture {
                self.materials.batch = Some(id);
            }
        }
        if finished {
            self.material_result(&item, effects);
        }
    }

    fn material_result(&mut self, item: &Item<'_>, effects: &mut Vec<Effect>) {
        let (id, page) = (item.job.id, &self.materials);
        let follow = page.waiting.follow;
        match item.kind {
            Kind::Texture => {
                // There is nothing to choose from if it is the only one. A new description that was
                // begun in the meantime is not thrown away.
                let alone = matches!(self.textures()[..], [only] if only.id == id);
                let words = Some(page.form.text());
                if alone && page.step == Step::Texture && words == item.job.spec.written_prompt {
                    let tab = page.tab;
                    self.open_in_materials(id, effects);
                    self.materials.tab = tab;
                }
            }
            Kind::Maps => {
                let here = self.texture_file().as_deref() == item.input();
                if here && follow {
                    (self.materials.maps, self.materials.material) = (Some(id), None);
                }
                if !here || !follow || self.page != Page::Materials {
                    let name = crate::format::plain(&item.job.spec.title, 50);
                    self.notify(
                        NoticeLevel::Info,
                        format!("The material maps of \"{name}\" are finished."),
                    );
                }
            }
            Kind::Material => {
                if self.model_file(page.maps).as_deref() == item.input() && follow {
                    self.materials.material = Some(id);
                }
            }
            Kind::Pieces => {}
        }
    }

    /// Something was deleted. What was made from it stays.
    pub(in crate::state) fn materials_forget(&mut self, job: &Job, effects: &mut Vec<Effect>) {
        let Some(item) = Item::of(job) else { return };
        if item.kind != Kind::Texture {
            effects.extend(self.cover_file(job).map(Effect::DeleteCover));
        }
        let page = &mut self.materials;
        if page.batch == Some(job.id) {
            let others = self.jobs.iter().filter(|other| super::query::is_same_batch(job, other));
            page.batch = others.map(|other| other.id).max();
        }
        // The maps are left without their texture, but they can still be finished.
        if page.texture == Some(job.id) {
            page.texture = None;
        }
        if page.maps == Some(job.id) {
            page.maps = None;
            let texture = self.texture_file();
            let other =
                texture.and_then(|file| newest_done(&self.jobs, Kind::Maps, &file)).map(|j| j.id);
            // The finished version of the deleted maps can still be exported.
            if self.materials.material.is_none() {
                self.materials.maps = other;
            }
        }
        if self.materials.material == Some(job.id) {
            let maps = self.model_file(self.materials.maps);
            let other = maps.and_then(|file| newest_done(&self.jobs, Kind::Material, &file));
            self.materials.material = other.map(|job| job.id);
        }
        while !self.material_reached(self.materials.step) {
            let before = Step::ALL.iter().rev().find(|step| **step < self.materials.step);
            self.materials.step = before.copied().unwrap_or_default();
        }
        self.kit_forget(job.id);
    }

    /// The backend refused something, so a job that was sent may never appear.
    pub(in crate::state) fn materials_refused(&mut self) {
        self.materials.waiting.starting = None;
        self.materials.kit_waiting.starting = None;
    }

    /// Loads what the stage shows in 3D and what is likely to be looked at next.
    pub(in crate::state) fn load_solids(&mut self) -> Option<Effect> {
        if self.page != Page::Materials || self.compare.is_some() {
            return None;
        }
        let shown = self.stage_solid()?;
        if self.materials.solids.ready(&shown).is_some() {
            self.materials.last_drawn = Some(shown.clone());
        }
        let next = self.next_solids().into_iter().filter(|solid| *solid != shown);
        let wanted: Vec<_> = std::iter::once(shown.clone()).chain(next).collect();
        self.materials.solids.need(&wanted).map(Effect::LoadSolid)
    }
}
