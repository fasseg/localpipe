//! How the 3D page changes: what the user does, and what finished jobs lead to.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lp_core::api::{Command, NoticeLevel};
use lp_core::asset::PREPARE;
use lp_core::rig::RIG;
use lp_core::{Job, JobId, JobStatus, ParamValue};

use super::asset::{Asset, CUT_OUT, Chain, newest_done};
use super::prepare::{Kind, Prepare};
use super::shape::{Quality, Seed, Shape};
use super::skeleton::Skeleton;
use super::{From, Input, Look, Message, ModelNext, STEP_HEIGHT, Seen, Step};
use crate::state::create::Known;
use crate::state::made::{Made, What, file_of, is_kept, what};
use crate::state::{Effect, List, Page, State};

impl State {
    pub(in crate::state) fn update_studio(&mut self, message: Message, effects: &mut Vec<Effect>) {
        let studio = &mut self.studio;
        match message {
            Message::Show(step) => {
                if self.studio_reached(step) {
                    self.show_step(step, effects);
                }
            }
            Message::New => {
                studio.clear();
                self.show_step(Step::Picture, effects);
            }
            Message::Open(id) => self.open_in_studio(id, effects),
            Message::Next => self.studio_next(effects),

            Message::Kind(kind) => {
                studio.set_kind(kind);
                if studio.ready.is_none() {
                    studio.prepare = Prepare::usual(kind, &studio.title);
                }
            }
            Message::From(from) => studio.from = from,
            Message::Words(message) => {
                let known = Known { presets: &self.presets, addons: &self.addons.list };
                studio.words.update(message, known);
            }
            Message::CancelPictures => {
                let batch = self.studio_batch();
                let active = batch.iter().filter(|job| !job.status.is_finished());
                effects.extend(active.map(|job| Effect::Send(Command::Cancel(job.id))));
            }
            Message::Pick(id) => self.pick(id, effects),
            Message::PickFile => effects.push(Effect::PickObject),
            Message::ImportPath => {
                if let Some(path) = self.typed_path() {
                    self.import_object(path, effects);
                }
            }
            Message::Import(path) => self.import_object(path, effects),
            Message::Imported(result) => {
                studio.importing = false;
                match result {
                    Ok((name, source)) => {
                        studio.from = From::Picture;
                        self.begin_with(source.path, name, None, effects);
                    }
                    Err(problem) => self.notify(NoticeLevel::Error, problem),
                }
            }
            Message::Inspected(path, seen) => self.inspected(&path, seen, effects),
            Message::Dismiss(id) => studio.dismissed = Some(id),

            Message::Shape(message) => studio.shape.update(message),
            Message::AnotherShape => self.vary(&[Seed::Structure, Seed::Surface], effects),
            Message::AnotherTexture => self.vary(&[Seed::Texture], effects),
            Message::Prepare(message) => studio.prepare.update(message),

            Message::Skeleton(message) => self.update_skeleton(message),
            Message::Guessed(path, guess) => self.joints_guessed(&path, guess),
            Message::MoveJoints => self.move_joints(),
            Message::Acts(kind) => studio.acts = kind,
            Message::Act(act) => self.play(act),
            Message::Frame(now) => self.next_frame(now),
            Message::WithSkeleton(with) => studio.with_skeleton = with,

            Message::DraftInstead(id) => self.draft_instead(id, effects),

            Message::Camera(camera) => studio.camera = camera,
            Message::From3d(side) => studio.camera = studio.camera.looking_from(side),
            Message::Fit => self.fit_model(),
            Message::View(view) => studio.view = view,
            Message::ModelLoaded(path, result) => {
                studio.models.loaded(&path, result);
            }
            Message::Reload => {
                if let Some(path) = self.stage_path() {
                    self.studio.models.forget(&path);
                }
            }
        }
    }

    fn show_step(&mut self, step: Step, effects: &mut Vec<Effect>) {
        self.studio.step = step;
        self.zoom = Default::default();
        if step == Step::Skeleton {
            self.enter_skeleton();
        }
        let top = Step::ALL.iter().position(|other| *other == step).unwrap_or(0) as f32;
        effects.push(Effect::ScrollTo(List::Steps, top * STEP_HEIGHT));
    }

    fn studio_next(&mut self, effects: &mut Vec<Effect>) {
        if self.studio.step == Step::Export && self.export_folder().is_none() {
            effects.push(Effect::PickFolder(None));
            return;
        }
        if self.studio_blocked().is_some() {
            return;
        }
        match self.studio.step {
            Step::Picture if self.studio.from == From::Words => self.make_pictures(effects),
            Step::Picture if self.studio.cut_out.is_some() => {
                self.show_step(Step::CutOut, effects);
            }
            Step::Picture => self.cut_out(effects),
            Step::CutOut if self.studio.cut_out.is_some() => self.show_step(Step::Model, effects),
            Step::CutOut => self.cut_out(effects),
            Step::Model => match self.studio_model_next() {
                ModelNext::Continue => self.show_step(Step::Prepare, effects),
                ModelNext::Show(id) => self.open_in_studio(id, effects),
                ModelNext::Make => {
                    let workflow = self.studio.shape.workflow();
                    let params = self.shape_params();
                    self.make(Step::Model, workflow, params, effects);
                }
            },
            Step::Prepare => match self.studio_prepare_next() {
                ModelNext::Continue => self.show_step(self.studio.after_prepare(), effects),
                ModelNext::Show(id) => self.open_in_studio(id, effects),
                ModelNext::Make => {
                    let params = self.prepare_params();
                    self.make(Step::Prepare, PREPARE, params, effects);
                }
            },
            Step::Skeleton => match self.studio_skeleton_next() {
                ModelNext::Continue => self.show_step(Step::Export, effects),
                ModelNext::Show(id) => self.open_in_studio(id, effects),
                ModelNext::Make => {
                    let params = self.skeleton_params();
                    self.make(Step::Skeleton, RIG, params, effects);
                }
            },
            Step::Export => self.export(false, effects),
        }
    }

    fn make_pictures(&mut self, effects: &mut Vec<Effect>) {
        let Ok(specs) = self.specs_of(&self.studio.words) else { return };
        self.studio.starting = Some(Step::Picture);
        self.studio.words.seed_locked = false;
        self.studio.words.advance_seed();
        self.queue(specs, effects);
    }

    fn make(
        &mut self,
        step: Step,
        workflow: &str,
        params: Option<BTreeMap<String, ParamValue>>,
        effects: &mut Vec<Effect>,
    ) {
        let Some(params) = params else { return };
        let spec = self.studio_spec(workflow, params);
        self.studio.starting = Some(step);
        (self.studio.follow, self.studio.dismissed) = (true, None);
        self.queue(vec![spec], effects);
    }

    /// Makes the shown model again with new random decisions and otherwise the same settings.
    fn vary(&mut self, seeds: &[Seed], effects: &mut Vec<Effect>) {
        let Some(job) = self.studio.model.and_then(|id| self.jobs.get(id)) else { return };
        let mut shape = Shape { advanced: self.studio.shape.advanced, ..Shape::from_job(job) };
        seeds.iter().for_each(|seed| shape.roll(*seed));
        if self.studio_working(Step::Model).is_some()
            || self.studio.starting.is_some()
            || self.model_source_blocked().is_some()
            || self.models_missing(shape.workflow()).is_some()
        {
            return;
        }
        self.studio.shape = shape;
        let workflow = self.studio.shape.workflow();
        let params = self.shape_params();
        self.make(Step::Model, workflow, params, effects);
    }

    fn draft_instead(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        self.go(Page::Studio, effects);
        self.open_in_studio(id, effects);
        let Some(job) = self.jobs.get(id) else { return };
        let mut shape = Shape::from_job(job);
        shape.set_quality(Quality::Draft);
        let workflow = shape.workflow();
        self.studio.shape = shape;
        self.show_step(Step::Model, effects);
        // The cut-out is looked at again, but it was good enough for the first attempt.
        if self.models_missing(workflow).is_none()
            && self.studio_working(Step::Model).is_none()
            && self.studio.starting.is_none()
        {
            let params = self.shape_params();
            self.make(Step::Model, workflow, params, effects);
        }
    }

    // --- The first two steps ---

    /// Starts with the picture of a job. Cut-outs and models open with all that led to them.
    pub(in crate::state) fn pick(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        let Some(job) = self.jobs.get(id).filter(|job| is_kept(job)) else { return };
        if what(job) != Some(What::Picture) {
            self.open_in_studio(id, effects);
            return;
        }
        let Some(path) = file_of(job).map(|file| file.to_string_lossy().into_owned()) else {
            return;
        };
        let prompt = Made::of(job).map(|made| made.prompt().to_owned());
        let title = job.spec.title.clone();
        if Kind::of_preset(job.spec.preset.as_deref()).is_some() {
            if !self.studio_batch().iter().any(|other| other.id == id) {
                self.describe(&job.clone());
            }
            self.studio.from = From::Words;
        } else {
            self.studio.from = From::Picture;
        }
        self.begin_with(path, title, prompt, effects);
    }

    fn begin_with(
        &mut self,
        path: String,
        title: String,
        prompt: Option<String>,
        effects: &mut Vec<Effect>,
    ) {
        self.studio.begin(path.clone(), title, prompt);
        self.show_step(Step::CutOut, effects);
        effects.push(Effect::Inspect(path));
    }

    pub(in crate::state) fn import_object(&mut self, path: PathBuf, effects: &mut Vec<Effect>) {
        self.studio.importing = true;
        self.show_step(Step::Picture, effects);
        self.studio.from = From::Picture;
        effects.push(Effect::ImportObject(path));
    }

    fn inspected(&mut self, path: &str, seen: Option<Seen>, effects: &mut Vec<Effect>) {
        let look = seen.map_or(Look::Missing, Look::Known);
        let studio = &mut self.studio;
        let mut is_picture = false;
        if let Some(input) = studio.picture.as_mut().filter(|input| input.path == path) {
            (input.look, is_picture) = (look, true);
        }
        let mut is_cut_out = false;
        if let Some(input) = studio.cut_out.as_mut().filter(|input| input.path == path) {
            (input.look, is_cut_out) = (look, true);
        }
        if !studio.lead {
            return;
        }
        if is_cut_out {
            studio.lead = false;
            // A problem has to be seen before it costs minutes.
            if seen.is_some_and(|seen| !seen.empty && !seen.cut_off) && studio.step == Step::CutOut
            {
                self.show_step(Step::Model, effects);
            }
        } else if is_picture {
            match seen {
                Some(seen) if seen.problem().is_some() => self.show_step(Step::Picture, effects),
                Some(_) => self.cut_out(effects),
                None => self.show_step(Step::Picture, effects),
            }
        }
    }

    /// Removes the background, unless that was done before or there is none.
    fn cut_out(&mut self, effects: &mut Vec<Effect>) {
        self.studio.lead = true;
        if self.studio.step != Step::CutOut {
            self.show_step(Step::CutOut, effects);
        }
        let Some(picture) = self.studio.picture.clone() else { return };
        if picture.seen().is_some_and(|seen| seen.transparent) {
            self.studio.cut_out = Some(picture.clone());
            let seen = picture.seen();
            self.inspected(&picture.path, seen, effects);
            return;
        }
        let done = newest_done(&self.jobs, What::CutOut, &picture.path).and_then(file_of);
        if let Some(file) = done.map(|file| file.to_string_lossy().into_owned()) {
            self.take_cut_out(file, effects);
        } else if self.studio_working(Step::CutOut).is_none()
            && self.models_missing(CUT_OUT).is_none()
        {
            let image = ("image".to_owned(), ParamValue::Text(picture.path));
            self.make(Step::CutOut, CUT_OUT, Some([image].into()), effects);
        }
    }

    fn take_cut_out(&mut self, path: String, effects: &mut Vec<Effect>) {
        self.studio.cut_out = Some(Input::new(path.clone()));
        effects.push(Effect::Inspect(path));
    }

    // --- Opening something older ---

    pub(in crate::state) fn open_in_studio(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        let Some(job) = self.jobs.get(id).cloned() else { return };
        let Some(what) = what(&job) else { return };
        let chain = Chain::of(&job, &self.jobs);
        if what == What::Picture {
            self.open_batch(&job, effects);
            return;
        }
        let object = self.studio.cut_out.as_ref().map(|input| &input.path);
        let is_same = chain.cut_out.is_some() && chain.cut_out.as_ref() == object;
        if !is_same {
            self.open_object(&job, &chain, effects);
        }

        let model_before = self.studio.model;
        // After a failed attempt there may still be an earlier version.
        let earlier = || {
            let object = chain.cut_out.as_ref().filter(|_| what == What::Model)?;
            newest_done(&self.jobs, What::Model, object).map(|job| job.id)
        };
        self.studio.model = chain.model.or_else(earlier);
        let file = self.model_file(self.studio.model);
        let newest = file.and_then(|file| newest_done(&self.jobs, What::Ready, &file));
        self.studio.ready = chain.ready.or(newest.map(|job| job.id));
        let file = self.model_file(self.studio.ready);
        let newest = file.and_then(|file| newest_done(&self.jobs, What::Rigged, &file));
        self.studio.rigged = chain.rigged.or(newest.map(|job| job.id));
        let shown = if what == What::Ready { chain.ready } else { chain.rigged.or(chain.ready) };
        self.studio.shown = shown.or(self.studio.model);
        // A job that is not finished yet is what the user wants to see next.
        self.studio.follow = !job.status.is_finished() || self.studio.shown != Some(id);
        if model_before != self.studio.model || !is_same {
            self.fill_shape(&job);
        }
        let is_prepared = matches!(what, What::Ready | What::Rigged);
        if !is_same || is_prepared || self.studio.model != model_before {
            self.fill_prepare(&job, is_same);
        }
        self.fill_skeleton(&job);

        let own = match what {
            What::Picture => Step::Picture,
            What::CutOut if job.status == JobStatus::Succeeded => Step::Model,
            What::CutOut => Step::CutOut,
            What::Model => Step::Model,
            What::Ready => Step::Prepare,
            What::Rigged => Step::Skeleton,
        };
        let step = self.studio.step;
        if !is_same || step < Step::Model || !self.studio_reached(step) {
            self.show_step(own, effects);
        }
    }

    /// Everything about the object that all its versions share.
    fn open_object(&mut self, job: &Job, chain: &Chain, effects: &mut Vec<Effect>) {
        self.studio.clear();
        let studio = &mut self.studio;
        (studio.title, studio.prompt) = (job.spec.title.clone(), job.spec.written_prompt.clone());
        if let Some(kind) = Kind::of_preset(job.spec.preset.as_deref()) {
            studio.set_kind(kind);
        }
        studio.picture = chain.picture.clone().map(Input::new);
        studio.cut_out = chain.cut_out.clone().map(Input::new);
        studio.from = From::Picture;
        let files = [&chain.picture, &chain.cut_out].into_iter().flatten();
        let mut files: Vec<&String> = files.collect();
        files.dedup();
        effects.extend(files.into_iter().map(|path| Effect::Inspect(path.clone())));

        let maker = chain.picture.as_ref().and_then(|path| self.jobs.maker(Path::new(path)));
        let Some(maker) = maker.cloned() else { return };
        if Kind::of_preset(maker.spec.preset.as_deref()).is_some() {
            self.describe(&maker);
        }
    }

    /// Fills the first step with the description that led to these pictures.
    fn describe(&mut self, job: &Job) {
        let images = self.studio.words.images;
        let known = Known { presets: &self.presets, addons: &self.addons.list };
        self.studio.words.reuse(job, known);
        (self.studio.words.images, self.studio.words.seed_locked) = (images, false);
        self.studio.words.loras.clear();
        self.studio.words.advance_seed();
        if let Some(kind) = Kind::of_preset(job.spec.preset.as_deref()) {
            self.studio.set_kind(kind);
        }
        (self.studio.batch, self.studio.from) = (Some(job.id), From::Words);
    }

    fn open_batch(&mut self, job: &Job, effects: &mut Vec<Effect>) {
        self.studio.clear();
        self.describe(job);
        self.show_step(Step::Picture, effects);
    }

    /// The settings of this job, or of the model on the page. After a draft, the full version is
    /// next.
    fn fill_shape(&mut self, job: &Job) {
        let model = self.studio.model.and_then(|id| self.jobs.get(id));
        let own = Some(job).filter(|job| what(job) == Some(What::Model));
        let Some(job) = own.or(model) else { return };
        let mut shape = Shape { advanced: self.studio.shape.advanced, ..Shape::from_job(job) };
        if job.status == JobStatus::Succeeded && shape.quality == Quality::Draft {
            shape.set_quality(Quality::Standard);
        }
        self.studio.shape = shape;
    }

    fn fill_prepare(&mut self, job: &Job, is_same: bool) {
        let ready = self.studio.ready.and_then(|id| self.jobs.get(id));
        let own = Some(job).filter(|job| what(job) == Some(What::Ready));
        if let Some(job) = own.or(ready) {
            self.studio.prepare = Prepare::from_job(job);
        } else if !is_same {
            // Another version of the same object keeps its size and name.
            self.studio.prepare = Prepare::usual(self.studio.kind, &self.studio.title);
        }
    }

    /// Joints that the user has moved since then stay, unless this is about another version.
    fn fill_skeleton(&mut self, job: &Job) {
        let file = self.model_file(self.studio.ready);
        let placed = file.is_some_and(|file| self.studio.skeleton.joints_of(&file).is_some());
        let rigged = self.studio.rigged.and_then(|id| self.jobs.get(id)).filter(|_| !placed);
        let own = Some(job).filter(|job| what(job) == Some(What::Rigged));
        let Some(job) = own.or(rigged) else { return };
        if self.skeleton_params().as_ref() != Some(&job.spec.params) {
            self.studio.skeleton = Skeleton::from_job(job).like(&self.studio.skeleton);
        }
    }

    /// Continues with the newest work after the start of the app.
    pub(in crate::state) fn restore_studio(&mut self, effects: &mut Vec<Effect>) {
        let for_3d = |job: &&Job| {
            job.status != JobStatus::Cancelled
                && match what(job) {
                    Some(What::Picture) => Kind::of_preset(job.spec.preset.as_deref()).is_some(),
                    other => other.is_some(),
                }
        };
        let newest = self.jobs.iter().filter(for_3d).max_by_key(|job| job.id).map(|job| job.id);
        if let Some(id) = newest {
            self.open_in_studio(id, effects);
        }
        self.studio.follow = true;
    }

    // --- What the backend reports ---

    /// Call for every job that was added or has changed. `added` if it was not known before, and
    /// `finished` if it has just succeeded.
    pub(in crate::state) fn studio_job_changed(
        &mut self,
        id: JobId,
        added: bool,
        finished: bool,
        effects: &mut Vec<Effect>,
    ) {
        let Some(job) = self.jobs.get(id).cloned() else { return };
        let Some(what) = what(&job) else { return };
        let step = match what {
            What::Picture => Step::Picture,
            What::CutOut => Step::CutOut,
            What::Model => Step::Model,
            What::Ready => Step::Prepare,
            What::Rigged => Step::Skeleton,
        };
        let is_expected = match step {
            Step::Picture => Kind::of_preset(job.spec.preset.as_deref()) == Some(self.studio.kind),
            _ => self.studio_job(step).is_some_and(|newest| newest.id == id),
        };
        if self.studio.starting == Some(step) && is_expected && added {
            self.studio.starting = None;
            if step == Step::Picture {
                self.studio.batch = Some(id);
            }
        }
        if finished {
            self.studio_result(&job, what, effects);
        }
    }

    fn studio_result(&mut self, job: &Job, what: What, effects: &mut Vec<Effect>) {
        let studio = &self.studio;
        let is = |input: &Option<Input>, path: &str| input.as_ref().is_some_and(|i| i.path == path);
        let Some(asset) = Asset::of(job) else { return };
        match what {
            What::Picture => {}
            What::CutOut => {
                if is(&studio.picture, asset.input())
                    && studio.cut_out.is_none()
                    && let Some(file) = file_of(job)
                {
                    self.take_cut_out(file.to_string_lossy().into_owned(), effects);
                }
            }
            What::Model => {
                let here = is(&studio.cut_out, asset.input());
                if here && studio.follow {
                    self.open_in_studio(job.id, effects);
                    self.studio.follow = true;
                }
                if !here || !self.studio.follow || self.page != Page::Studio {
                    let name = crate::format::plain(&job.spec.title, 50);
                    let text = format!("The 3D model \"{name}\" is finished.");
                    self.notify(NoticeLevel::Info, text);
                }
            }
            What::Ready => {
                if self.model_file(studio.model).as_deref() == Some(asset.input()) {
                    (self.studio.ready, self.studio.rigged) = (Some(job.id), None);
                    if self.studio.follow {
                        self.studio.shown = Some(job.id);
                    }
                }
            }
            What::Rigged => {
                let here = self.model_file(studio.ready).as_deref() == Some(asset.input());
                // Whoever moves joints in the meantime is not done with them.
                let is_wanted = here
                    && studio.follow
                    && self.skeleton_params().as_ref() == Some(&job.spec.params);
                if here {
                    self.studio.rigged = Some(job.id);
                }
                if is_wanted {
                    self.studio.shown = Some(job.id);
                }
                if !is_wanted || self.page != Page::Studio {
                    let name = crate::format::plain(&job.spec.title, 50);
                    let text = format!("The skeleton of \"{name}\" is finished.");
                    self.notify(NoticeLevel::Info, text);
                }
            }
        }
    }

    /// Something was deleted. What was made from it stays.
    pub(in crate::state) fn studio_forget(&mut self, job: &Job, effects: &mut Vec<Effect>) {
        let Some(file) = file_of(job) else { return };
        let path = file.to_string_lossy();
        if what(job).is_some_and(What::is_model) {
            let absolute = self.absolute(file);
            effects.extend(self.cover_file(job).map(Effect::DeleteCover));
            self.studio.models.forget(&absolute);
        }
        let studio = &mut self.studio;
        for input in [&mut studio.picture, &mut studio.cut_out].into_iter().flatten() {
            if input.path == path {
                input.look = Look::Missing;
            }
        }
        if studio.model == Some(job.id) {
            studio.model = None;
            let object = studio.cut_out.as_ref().map(|input| input.path.clone());
            let other = object.and_then(|path| newest_done(&self.jobs, What::Model, &path));
            // The prepared version of the deleted model can still be exported.
            let is_last = self.studio.ready.is_none() && self.studio.rigged.is_none();
            if let Some(other) = other.filter(|_| is_last) {
                self.studio.model = Some(other.id);
            }
        }
        if self.studio.ready == Some(job.id) {
            let source = self.model_file(self.studio.model);
            let other = source.and_then(|path| newest_done(&self.jobs, What::Ready, &path));
            // A character that was made from the deleted version can still be exported.
            self.studio.ready = other.filter(|_| self.studio.rigged.is_none()).map(|job| job.id);
        }
        if self.studio.rigged == Some(job.id) {
            let source = self.model_file(self.studio.ready);
            let other = source.and_then(|path| newest_done(&self.jobs, What::Rigged, &path));
            self.studio.rigged = other.map(|job| job.id);
        }
        if self.studio.batch == Some(job.id) {
            let others = self.jobs.iter().filter(|other| {
                other.spec.preset == job.spec.preset
                    && other.spec.params.get("prompt") == job.spec.params.get("prompt")
                    && what(other) == Some(What::Picture)
            });
            self.studio.batch = others.map(|other| other.id).max();
        }
        if self.studio.shown == Some(job.id) {
            let studio = &self.studio;
            let next = match what(job) {
                Some(What::Rigged) => studio.ready.or(studio.model),
                _ => studio.model.or(studio.ready),
            };
            self.studio.shown = next.or(studio.rigged);
        }
        while !self.studio_reached(self.studio.step) {
            let before = Step::ALL.iter().rev().find(|step| **step < self.studio.step);
            self.studio.step = before.copied().unwrap_or_default();
        }
    }

    /// The backend refused something, so a job that was sent may never appear.
    pub(in crate::state) fn studio_refused(&mut self) {
        self.studio.starting = None;
    }

    /// Loads the model on the stage and the versions that are likely to be looked at next.
    pub(in crate::state) fn load_models(&mut self) -> Option<Effect> {
        let studio = &self.studio;
        if self.page != Page::Studio || studio.step < Step::Model || self.compare.is_some() {
            return None;
        }
        let shown = self.stage_path()?;
        if studio.models.ready(&shown).is_some() {
            self.studio.last_drawn = Some(shown.clone());
        }
        let mut wanted = vec![shown];
        for id in [self.studio.model, self.studio.ready, self.studio.rigged] {
            let path = self.model_file(id).map(|file| self.absolute(file));
            wanted.extend(path.filter(|path| !wanted.contains(path)));
        }
        self.studio.models.need(&wanted).map(Effect::LoadModel)
    }
}
