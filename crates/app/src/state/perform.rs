//! Actions that involve several parts of the state.

use std::path::{Path, PathBuf};

use lp_core::api::{Command, EngineState, NoticeLevel};
use lp_core::asset::is_tool_job;
use lp_core::{AddonKind, Job, JobId, JobSpec, JobStatus};
use lp_viewport::Camera;

use super::actions::{self, Action, On};
use super::compare::{self, Compare, Shot};
use super::create::{self, Measured, Shown};
use super::made::{Made, file_of, is_kept};
use super::materials;
use super::studio;
use super::training;
use super::workflow::{Task, Use};
use super::{
    Dialog, Effect, List, Menu, Page, Press, Screen, State, Target, addons, can_download, library,
    mask, result_source,
};

impl State {
    pub(super) fn go(&mut self, page: Page, effects: &mut Vec<Effect>) {
        (self.menu, self.compare) = (None, None);
        self.save_training(effects);
        if self.page != page {
            self.key_wanted_on = None;
            self.zoom = Default::default();
        }
        self.page = page;
        // A list that is shown again starts at the top unless it is told otherwise.
        effects.extend(match page {
            Page::Library => Some(Effect::ScrollTo(List::Library, self.library.grid.offset)),
            Page::Addons => self.scroll_addons(),
            _ => None,
        });
    }

    fn scroll_addons(&self) -> Option<Effect> {
        let addons = &self.addons;
        match addons.tab {
            addons::Tab::Installed => Some(Effect::ScrollTo(List::Addons, addons.grid.offset)),
            addons::Tab::Online => Some(Effect::ScrollTo(List::Online, addons.online.grid.offset)),
            addons::Tab::Own => None,
        }
    }

    pub(super) fn update_addons(&mut self, message: addons::Message, effects: &mut Vec<Effect>) {
        self.save_training(effects);
        let family = self.current_family();
        let (command, to_top) = self.addons.update(message, &family);
        effects.extend(command.map(Effect::Send));
        if to_top {
            effects.extend(self.scroll_addons());
        }
    }

    pub(super) fn import(&mut self, index: usize, path: PathBuf, effects: &mut Vec<Effect>) {
        self.create.importing = Some(index);
        effects.push(Effect::Import(index, path));
    }

    pub(super) fn import_addon(
        &mut self,
        kind: AddonKind,
        source: PathBuf,
        effects: &mut Vec<Effect>,
    ) {
        let name = source.file_name().unwrap_or_default().to_string_lossy();
        self.addons.importing.push(crate::format::plain(&name, 40));
        effects.push(Effect::Send(Command::ImportAddon { kind, source }));
    }

    pub(super) fn dropped(&mut self, path: PathBuf, effects: &mut Vec<Effect>) {
        if self.screen != Screen::Main || self.dialog.is_some() {
            return;
        }
        let is_model = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("safetensors"));
        if is_model {
            let kind = self.addons.kind.unwrap_or(AddonKind::Lora);
            self.import_addon(kind, path, effects);
            return;
        }
        if self.page == Page::Studio {
            self.import_object(path, effects);
            return;
        }
        if self.page == Page::Materials {
            self.import_photo(path, effects);
            return;
        }
        if self.page == Page::Addons && self.addons.tab == addons::Tab::Own {
            self.import_for_training(vec![path], effects);
            return;
        }
        self.go(Page::Create, effects);
        // While editing, another picture is more likely an addition than a replacement.
        let editing = self.create.task() == Task::With(Use::Edit);
        let index = if editing { self.create.sources.len().min(2) } else { 0 };
        self.import(index, path, effects);
    }

    pub(super) fn generate(&mut self, effects: &mut Vec<Effect>) {
        if self.screen != Screen::Main || self.dialog.is_some() || self.compare.is_some() {
            return;
        }
        match self.page {
            Page::Create => self.start_form(effects),
            Page::Studio => self.update_studio(studio::Message::Next, effects),
            Page::Materials => self.update_materials(materials::Message::Next, effects),
            Page::Addons if self.visible_training().is_some() => {
                self.update_training(training::Message::Next, effects);
            }
            _ => {}
        }
    }

    fn start_form(&mut self, effects: &mut Vec<Effect>) {
        let Ok(specs) = self.specs() else { return };
        if self.create.is_repainting()
            && let Some(mask) = self.create.mask.as_ref().filter(|mask| mask.saved.is_none())
        {
            if !std::mem::replace(&mut self.create.saving_mask, true) {
                effects.push(Effect::SaveMask(mask.revision, mask.snapshot()));
            }
            return;
        }
        self.enqueue(specs, effects);
        self.create.advance_seed();
    }

    pub(super) fn mask_saved(
        &mut self,
        revision: u64,
        result: Result<PathBuf, String>,
        effects: &mut Vec<Effect>,
    ) {
        let waiting = std::mem::take(&mut self.create.saving_mask);
        match result {
            Ok(file) => {
                self.create.mask_saved(revision, file);
                if waiting {
                    self.start_form(effects);
                }
            }
            Err(problem) => self.notify(NoticeLevel::Error, problem),
        }
    }

    /// Adds jobs to the queue and starts the engine if they need it.
    pub(super) fn queue(&self, specs: Vec<JobSpec>, effects: &mut Vec<Effect>) {
        let for_engine = specs.iter().any(|spec| !is_tool_job(&spec.workflow));
        if for_engine && matches!(self.engine, EngineState::Stopped | EngineState::Failed { .. }) {
            effects.push(Effect::Send(Command::StartEngine));
        }
        effects.extend(specs.into_iter().map(|spec| Effect::Send(Command::Enqueue(spec))));
    }

    fn enqueue(&mut self, specs: Vec<JobSpec>, effects: &mut Vec<Effect>) {
        let count = specs.len();
        self.queue(specs, effects);
        self.create.shown = Shown::Latest;
        if self.page != Page::Create {
            let images = if count == 1 { "1 image" } else { &format!("{count} images") };
            self.notify(NoticeLevel::Info, format!("Added {images} to the queue."));
        }
    }

    /// Adds jobs that do not come from the form, or offers the models they need.
    fn start(&mut self, specs: Vec<JobSpec>, effects: &mut Vec<Effect>) {
        if !self.lacks_models(&specs, effects) {
            self.enqueue(specs, effects);
        }
    }

    fn lacks_models(&mut self, specs: &[JobSpec], effects: &mut Vec<Effect>) -> bool {
        let name = specs.first().and_then(|spec| super::workflow::template(&spec.workflow));
        let lacking =
            name.filter(|name| self.missing(self.templates.models(name)).next().is_some());
        if let Some(name) = lacking {
            self.ask(Dialog::NeedsModels(name), effects);
        }
        lacking.is_some()
    }

    fn remove_background(&mut self, spec: JobSpec, effects: &mut Vec<Effect>) {
        let specs = vec![spec];
        if !self.lacks_models(&specs, effects) {
            self.queue(specs, effects);
            let text = "The background is being removed. The result appears in the library.";
            self.notify(NoticeLevel::Info, text.into());
        }
    }

    pub(super) fn act(&mut self, On { action, job: id }: On, effects: &mut Vec<Effect>) {
        let Some(job) = self.jobs.get(id).filter(|job| is_kept(job)) else { return };
        match action {
            Action::Start(purpose) => self.start_from(id, purpose, effects),
            Action::Upscale => {
                let spec = actions::upscale(job).into_iter().collect();
                self.start(spec, effects);
            }
            Action::Variations => {
                let specs = actions::variations(job);
                self.start(specs, effects);
            }
            Action::Reuse => self.reuse(id, effects),
            Action::Compare => self.compare = self.comparison(job),
            Action::Favourite => {
                let favourite = !job.favourite;
                effects.push(Effect::Send(Command::SetFavourite { job: id, favourite }));
            }
            Action::OpenFolder => {
                let output = self.output(job);
                if let Some(folder) = output.as_deref().and_then(Path::parent) {
                    effects.push(Effect::OpenFolder(folder.to_owned()));
                }
            }
            Action::RemoveBackground => {
                if let Some(spec) = actions::remove_background(job) {
                    self.remove_background(spec, effects);
                }
            }
            Action::Make3d => {
                self.go(Page::Studio, effects);
                self.pick(id, effects);
            }
            Action::OpenIn3d => {
                self.go(Page::Studio, effects);
                self.open_in_studio(id, effects);
            }
            Action::MakeTexture => {
                self.go(Page::Materials, effects);
                self.take_photo(id, effects);
            }
            Action::OpenInMaterials => {
                self.go(Page::Materials, effects);
                self.open_in_materials(id, effects);
            }
            Action::UseForTraining => self.use_for_training(&[id], effects),
            Action::Delete => self.ask(Dialog::DeleteResults(vec![id]), effects),
            Action::Show => {
                self.create.shown = Shown::Job(id);
                self.go(Page::Create, effects);
            }
        }
    }

    fn start_from(&mut self, id: JobId, purpose: Use, effects: &mut Vec<Effect>) {
        let Some(job) = self.jobs.get(id) else { return };
        let Some(source) = result_source(job) else { return };
        let prompt = Made::of(job).map(|made| made.prompt().to_owned());
        self.create.set_source(0, source);
        self.create.sources.truncate(1);
        self.edit(create::Message::Use(purpose));
        // The old description is a good start for changing the whole picture, but not for
        // describing a part of it or an edit.
        if purpose == Use::Change
            && self.create.prompt_text().is_empty()
            && let Some(prompt) = prompt
        {
            self.edit(create::Message::Insert(prompt));
        }
        if purpose != Use::Repaint {
            self.create.shown = Shown::Job(id);
        }
        self.go(Page::Create, effects);
    }

    pub(super) fn edit(&mut self, message: create::Message) {
        let known = create::Known { presets: &self.presets, addons: &self.addons.list };
        self.create.update(message, known);
    }

    fn reuse(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        let mut id = id;
        // Upscaling has no settings of its own. What counts is how the picture was made.
        while let Some(made) = self.jobs.get(id).and_then(Made::of)
            && made.task == Task::Upscale
        {
            let source = made.sources().first().and_then(|path| self.jobs.maker(Path::new(path)));
            let Some(source) = source.filter(|source| source.id != id) else { break };
            id = source.id;
            let text = "These are the settings of the picture before it was enlarged.";
            self.notify(NoticeLevel::Info, text.into());
        }
        let Some(job) = self.jobs.get(id) else { return };
        let known = create::Known { presets: &self.presets, addons: &self.addons.list };
        self.create.reuse(job, known);

        let paths: Vec<String> = self.create.sources.iter().map(|s| s.path.clone()).collect();
        for path in paths {
            let maker = self.jobs.maker(Path::new(&path)).and_then(result_source);
            match maker.map(|source| source.size) {
                Some(Measured::Known(width, height)) => {
                    self.create.measured(&path, Some((width, height)));
                }
                _ => effects.push(Effect::Measure(path)),
            }
        }
        effects.extend(self.create.mask_file.clone().map(Effect::LoadMask));
        self.go(Page::Create, effects);
    }

    /// With the picture it was made from, otherwise with the one before it.
    fn comparison(&self, job: &Job) -> Option<Compare> {
        let made = Made::of(job)?;
        let after = self.shot(job, "This picture")?;
        let source = made.sources().first().map(|path| {
            let maker = self.jobs.maker(Path::new(path)).and_then(|job| self.shot(job, "Before"));
            maker.unwrap_or(Shot {
                path: (*path).to_owned(),
                name: "Before".into(),
                size: None,
                about: None,
            })
        });
        let other = || {
            let others = self.recent().skip_while(|other| other.id != job.id).skip(1);
            let other = others.chain(self.recent()).find(|other| other.id != job.id)?;
            self.shot(other, "Other picture")
        };
        Some(Compare::new(source.or_else(other)?, after))
    }

    pub fn shot(&self, job: &Job, name: &'static str) -> Option<Shot> {
        let path = file_of(job)?.to_string_lossy().into_owned();
        Some(Shot { path, name: name.into(), size: Some(Made::of(job)?.size()), about: None })
    }

    pub fn can_compare(&self, job: &Job) -> bool {
        Made::of(job).is_some_and(|made| !made.sources().is_empty())
            || self.recent().any(|other| other.id != job.id)
    }

    pub(super) fn locate(&mut self, id: JobId, effects: &mut Vec<Effect>) {
        if !self.library.shown.contains(&id) {
            let clear = library::Message::ClearFilters;
            self.library.update(clear, self.modifiers, &self.jobs);
        }
        self.library.selected = vec![id];
        let index = self.library.shown.iter().position(|shown| *shown == id);
        let offset = index.and_then(|index| self.reveal(index));
        self.library.grid.offset = offset.unwrap_or(self.library.grid.offset);
        self.go(Page::Library, effects);
    }

    fn reveal(&self, index: usize) -> Option<f32> {
        self.library.grid.reveal(index, self.library.shown.len(), library::CELLS)
    }

    pub(super) fn ask(&mut self, dialog: Dialog, effects: &mut Vec<Effect>) {
        self.menu = None;
        self.dialog = Some(dialog);
        effects.push(Effect::Focus(Target::Dialog));
    }

    pub(super) fn ask_if_busy(
        &mut self,
        dialog: Dialog,
        command: Command,
        effects: &mut Vec<Effect>,
    ) {
        if self.jobs.on_engine().is_none() {
            effects.push(Effect::Send(command));
        } else {
            self.ask(dialog, effects);
        }
    }

    pub(super) fn confirm(&mut self, effects: &mut Vec<Effect>) {
        let command = match self.dialog.take() {
            Some(Dialog::DeleteModel(id)) => Command::DeleteModel(id),
            Some(Dialog::DeleteResults(jobs)) => Command::DeleteResults(jobs),
            Some(Dialog::DeleteAddon(id)) => Command::DeleteAddon { kind: id.kind, file: id.file },
            Some(Dialog::DeleteTraining(id)) => return self.delete_training(id, effects),
            Some(Dialog::DescribeAgain) => return self.describe_pictures(true, effects),
            // Every choice has a button of its own.
            Some(Dialog::ForTraining(_)) => return,
            Some(Dialog::RemoveHost(host)) => Command::RemoveHost(host),
            Some(Dialog::NeedsModels(workflow)) => {
                let needed = self.templates.models(workflow).to_vec();
                self.download(&needed, effects);
                let text = "The download has started. You can follow it on the Models page.";
                self.notify(NoticeLevel::Info, text.into());
                return;
            }
            Some(Dialog::ReplaceExport(_)) => return self.export(true, effects),
            Some(Dialog::RunSetup) => Command::RunSetup,
            Some(Dialog::StopEngine) => Command::StopEngine,
            Some(Dialog::RestartEngine) => Command::RestartEngine,
            Some(Dialog::EngineFailure) => Command::StartEngine,
            None => return,
        };
        effects.push(Effect::Send(command));
    }

    pub(super) fn download(&self, needed: &[String], effects: &mut Vec<Effect>) {
        let missing = self.missing(needed).filter(|(id, state)| {
            can_download(state) && !self.model(id).is_some_and(|model| self.lacks_key(model))
        });
        effects.extend(missing.map(|(id, _)| Effect::Send(Command::DownloadModel(id.into()))));
    }

    /// Closes the innermost thing that is open.
    pub(super) fn escape(&mut self, effects: &mut Vec<Effect>) {
        if self.menu.is_some() {
            self.leave_menu(effects);
            return;
        }
        if self.dialog.take().is_some() {
            return;
        }
        if self.compare.take().is_some() {
            return;
        }
        match self.page {
            Page::Studio => self.studio.skeleton.chosen = None,
            Page::Library => self.library.selected.clear(),
            Page::Addons if self.addons.tab == addons::Tab::Online => {
                self.addons.online.selected = None;
            }
            Page::Addons if self.addons.tab == addons::Tab::Own => self.escape_in_training(),
            Page::Addons => self.addons.select(None),
            _ => {}
        }
    }

    /// Closes the menu. The keyboard goes back to where it came from.
    pub(super) fn leave_menu(&mut self, effects: &mut Vec<Effect>) {
        if let Some(menu) = self.menu.take()
            && self.in_menu
        {
            effects.push(Effect::Focus(Target::MenuButton(menu)));
        }
    }

    pub(super) fn move_focus(&mut self, backwards: bool, effects: &mut Vec<Effect>) {
        let enters = self.menu.is_some() && !self.in_menu;
        self.in_menu = self.menu.is_some();
        effects.push(if enters {
            Effect::Focus(Target::Menu)
        } else {
            Effect::MoveFocus { backwards }
        });
    }

    /// Handles a key that no control wanted.
    pub(super) fn press(&mut self, press: Press, effects: &mut Vec<Effect>) {
        // Only 3D models can be turned. Everywhere else, Shift makes no difference.
        let turns = matches!(self.page, Page::Studio | Page::Materials)
            && self.menu.is_none()
            && self.compare.is_none();
        let press = match press {
            Press::Turn(right, _) if !turns && right != 0 => {
                if right < 0 {
                    Press::Left
                } else {
                    Press::Right
                }
            }
            Press::Turn(_, down) if !turns => {
                if down < 0 {
                    Press::Up
                } else {
                    Press::Down
                }
            }
            other => other,
        };
        if self.menu.is_some() {
            if matches!(press, Press::Up | Press::Down) {
                self.move_focus(press == Press::Up, effects);
            }
            return;
        }
        if self.screen != Screen::Main || self.dialog.is_some() || self.closing {
            return;
        }
        if let Some(compare) = &mut self.compare {
            let change = match press {
                Press::Left => compare::Message::Divider(compare.divider - 0.05),
                Press::Right => compare::Message::Divider(compare.divider + 0.05),
                Press::ZoomIn => compare::Message::Zoom(compare.zoom.stepped(true)),
                Press::ZoomOut => compare::Message::Zoom(compare.zoom.stepped(false)),
                Press::ZoomFit => compare::Message::Zoom(Default::default()),
                _ => return,
            };
            compare.update(change);
            return;
        }
        match self.page {
            Page::Create => self.press_on_canvas(press),
            Page::Studio => self.press_in_studio(press),
            Page::Materials => self.press_in_materials(press, effects),
            Page::Library => self.press_in_library(press, effects),
            Page::Addons => self.press_in_training(press),
            _ => {}
        }
    }

    pub(super) fn press_zoom(&mut self, press: Press) {
        match press {
            Press::ZoomIn => self.zoom = self.zoom.stepped(true),
            Press::ZoomOut => self.zoom = self.zoom.stepped(false),
            Press::ZoomFit => self.zoom = Default::default(),
            _ => {}
        }
    }

    fn press_on_canvas(&mut self, press: Press) {
        self.press_zoom(press);
        if self.create.shown == Shown::Mask {
            let change = match press {
                Press::Undo => mask::Message::Undo,
                Press::Redo => mask::Message::Redo,
                Press::Smaller => mask::Message::Grow(-1),
                Press::Larger => mask::Message::Grow(1),
                _ => return,
            };
            if let Some(mask) = &mut self.create.mask {
                mask.update(change);
            }
            return;
        }
        let newer = match press {
            Press::Left => true,
            Press::Right => false,
            _ => return,
        };
        let results: Vec<JobId> = self.recent().map(|job| job.id).collect();
        let shown = self.shown_job().filter(|job| job.status == JobStatus::Succeeded);
        let at = shown.and_then(|job| results.iter().position(|id| *id == job.id));
        let next = match (at, newer) {
            (Some(at), true) => at.checked_sub(1),
            (Some(at), false) => Some(at + 1),
            (None, _) => Some(0),
        };
        if let Some(id) = next.and_then(|at| results.get(at)) {
            self.create.shown = Shown::Job(*id);
        }
    }

    fn press_in_studio(&mut self, press: Press) {
        if self.stage_path().is_none() || self.studio.step < studio::Step::Model {
            self.press_zoom(press);
            return;
        }
        if press == Press::Undo {
            self.handle(
                super::Message::Studio(studio::Message::Skeleton(studio::skeleton::Message::Undo)),
                &mut Vec::new(),
            );
            return;
        }
        if let Some(camera) = moved(self.studio.camera, press) {
            self.studio.camera = camera;
            return;
        }
        let models = self.studio_models().filter(|job| is_kept(job)).map(|job| job.id).collect();
        if let Some(id) = neighbour(models, self.studio.shown, press) {
            self.handle(super::Message::Studio(studio::Message::Open(id)), &mut Vec::new());
        }
    }

    fn press_in_materials(&mut self, press: Press, effects: &mut Vec<Effect>) {
        if self.stage_picture().is_some() || self.stage_solid().is_none() {
            self.press_zoom(press);
        } else if let Some(camera) = moved(self.materials.seen().camera, press) {
            self.update_materials(materials::Message::Camera(camera), effects);
            return;
        }
        let jobs = match self.materials.tab {
            materials::Tab::Material => self.material_ends(),
            materials::Tab::Pieces => self.kits().collect(),
        };
        let jobs = jobs.into_iter().filter(|job| is_kept(job)).map(|job| job.id).collect();
        let shown = self.material_on_page().map(|job| job.id);
        if let Some(id) = neighbour(jobs, shown, press) {
            self.open_in_materials(id, effects);
        }
    }

    fn press_in_library(&mut self, press: Press, effects: &mut Vec<Effect>) {
        let columns = self.library.grid.slice(self.library.shown.len(), library::CELLS).columns;
        let by = match press {
            Press::Left => -1,
            Press::Right => 1,
            Press::Up => -(columns as isize),
            Press::Down => columns as isize,
            Press::Delete if !self.library.selected.is_empty() => {
                self.ask(Dialog::DeleteResults(self.library.selected.clone()), effects);
                return;
            }
            Press::SelectAll => {
                self.library.update(library::Message::SelectAll, self.modifiers, &self.jobs);
                return;
            }
            _ => return,
        };
        if let Some(offset) = self.library.step(by).and_then(|index| self.reveal(index)) {
            self.library.grid.offset = offset;
            effects.push(Effect::ScrollTo(List::Library, offset));
        }
    }

    /// The menu belongs to something that can still be shown.
    pub fn is_open(&self, menu: Menu) -> bool {
        self.menu == Some(menu)
    }
}

/// What a key does to the view of a 3D model.
fn moved(camera: Camera, press: Press) -> Option<Camera> {
    /// In logical pixels, as if the user dragged.
    const TURN: f32 = 40.0;
    Some(match press {
        Press::ZoomIn => camera.zoomed(1.0),
        Press::ZoomOut => camera.zoomed(-1.0),
        Press::ZoomFit => camera.fitted(),
        Press::Turn(right, down) => {
            camera.turned(iced::Vector::new(f32::from(right), f32::from(down)) * TURN)
        }
        _ => return None,
    })
}

/// The one to the left or right of what is shown.
fn neighbour(all: Vec<JobId>, shown: Option<JobId>, press: Press) -> Option<JobId> {
    let at = all.iter().position(|id| Some(*id) == shown);
    let next = match (at, press) {
        (Some(at), Press::Left) => at.checked_sub(1),
        (Some(at), Press::Right) => Some(at + 1),
        (None, Press::Left | Press::Right) => Some(0),
        _ => None,
    };
    next.and_then(|at| all.get(at)).copied()
}
