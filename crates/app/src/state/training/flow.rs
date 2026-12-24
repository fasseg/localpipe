//! What happens to the trainings: actions of the user and news from the backend.

use lp_core::api::{Command, EngineState, NoticeLevel, Progress};
use lp_core::training::{MOST_PICTURES, Stage, TRAIN, Unready, is_run};
use lp_core::{AddonKind, Job, JobId, JobSpec, JobStatus, Training, TrainingId};

use super::{MOST_PROMPTS, Main, Message, NAME_LENGTH, Open, Pace, Step, one_line, trained_with};
use crate::state::compare::Compare;
use crate::state::made::{What, what};
use crate::state::workflow::Base;
use crate::state::{Dialog, Effect, List, Page, Press, State, addons, create};

impl State {
    pub(in crate::state) fn update_training(
        &mut self,
        message: Message,
        effects: &mut Vec<Effect>,
    ) {
        match message {
            Message::New => self.new_training(effects),
            Message::Open(id) => self.open_training(id, effects),
            Message::Close => self.close_training(effects),
            Message::Show(step) => {
                if self.training_reached(step) {
                    self.show_training_step(step, effects);
                }
            }
            Message::Next => self.training_next(effects),
            Message::PickFiles => effects.push(Effect::PickTrainingPictures),
            Message::Import(files) => self.import_for_training(files, effects),
            Message::Imported(visit, results) => {
                let Some(open) = self.training.open.as_mut().filter(|open| open.visit == visit)
                else {
                    return;
                };
                open.imported(results);
                self.read_pictures(effects);
                self.changed(effects);
            }
            Message::Take(training, jobs) => self.take_for_training(training, &jobs, effects),
            Message::Start => self.start_training(effects),
            Message::Pause(id) => effects.push(Effect::Send(Command::Cancel(id))),
            Message::GoOn(id) => self.go_on(id, effects),
            Message::Test => {
                self.save_training(effects);
                let missing = self.missing_tests();
                self.queue(missing, effects);
            }
            Message::Large(job) => self.show_large(job),
            Message::Compare(job) => self.compare_test(job),
            Message::Keep(stage) => self.keep(stage, effects),
            Message::Use(stage) => self.use_stage(stage, effects),
            Message::Save(change) => {
                if self.training.open.as_ref().is_some_and(|open| open.change == change) {
                    self.save_training(effects);
                }
            }
            other => self.edit_training(other, effects),
        }
    }

    /// Changes in the open training.
    fn edit_training(&mut self, message: Message, effects: &mut Vec<Effect>) {
        let Some(open) = &mut self.training.open else { return };
        match message {
            Message::Name(name) => open.now.name = one_line(&name),
            Message::RemovePicture(file) => {
                open.now.pictures.retain(|picture| picture.file != file);
                open.texts.remove(&file);
            }
            Message::CloseReport => open.import = Default::default(),
            Message::Subject(subject) => open.now.subject = subject,
            Message::Trigger(word) => open.now.trigger = one_line(&word),
            Message::Text(file, action) => open.write(&file, action),
            Message::Settings(settings) => {
                open.now.settings = settings.sanitized();
                open.seed = open.now.settings.seed.to_string();
            }
            Message::Seed(text) => {
                let digits = text.chars().filter(char::is_ascii_digit).take(9);
                open.seed = digits.collect();
                if let Ok(seed) = open.seed.parse() {
                    open.now.settings.seed = seed;
                }
            }
            Message::ToggleAdvanced => open.advanced = !open.advanced,
            Message::Run(run) => (open.run, open.large) = (Some(run), None),
            Message::TogglePrompts => open.prompts_open = !open.prompts_open,
            Message::Prompt(index, text) => {
                open.now.prompts = open.prompts();
                if let Some(prompt) = open.now.prompts.get_mut(index) {
                    *prompt = text;
                }
            }
            Message::AddPrompt => {
                open.now.prompts = open.prompts();
                if open.now.prompts.len() < MOST_PROMPTS {
                    // Like the others, it begins with the word that switches the LoRA on.
                    let word = open.now.trigger.trim();
                    let word = if word.is_empty() { "".into() } else { format!("{word}, ") };
                    open.now.prompts.push(word);
                }
            }
            Message::RemovePrompt(index) => {
                open.now.prompts = open.prompts();
                if open.now.prompts.len() > 1 && index < open.now.prompts.len() {
                    open.now.prompts.remove(index);
                }
            }
            Message::UsualPrompts => open.now.prompts.clear(),
            _ => return,
        }
        self.changed(effects);
    }

    // --- Saving ---

    /// Saves a moment after the last change.
    fn changed(&mut self, effects: &mut Vec<Effect>) {
        let change = self.training.next();
        if let Some(open) = &mut self.training.open {
            open.change = change;
            if open.has_changes() {
                effects.push(Effect::SaveTrainingLater(change));
            }
        }
    }

    /// Call before everything that needs the training as it is now, or that leaves it.
    pub(in crate::state) fn save_training(&mut self, effects: &mut Vec<Effect>) {
        let Some(open) = &mut self.training.open else { return };
        // The rest follows as soon as its id is known. Otherwise there would be two of it.
        if open.creating || !open.has_changes() {
            return;
        }
        open.creating = open.now.id == 0;
        open.saved = open.wanted();
        effects.push(Effect::Send(Command::SaveTraining(open.saved.clone())));
    }

    // --- Opening and closing ---

    fn show_trainings(&mut self, effects: &mut Vec<Effect>) {
        self.addons.tab = addons::Tab::Own;
        self.go(Page::Addons, effects);
    }

    fn new_training(&mut self, effects: &mut Vec<Effect>) {
        self.close_training(effects);
        self.show_trainings(effects);
        let training = Training::new(self.training.free_name());
        let visit = self.training.next();
        self.training.open = Some(Open::new(training, Step::Pictures, visit));
    }

    fn open_training(&mut self, id: TrainingId, effects: &mut Vec<Effect>) {
        self.show_trainings(effects);
        if self.training.open.as_ref().is_some_and(|open| open.now.id == id) {
            return;
        }
        self.close_training(effects);
        let Some(training) = self.training.get(id).cloned() else { return };
        let step = self.step_to_open(&training);
        let visit = self.training.next();
        self.training.open = Some(Open::new(training, step, visit));
    }

    /// Where there is something to do.
    fn step_to_open(&self, training: &Training) -> Step {
        let run = self.newest_run(training.id);
        if run.is_some_and(|run| run.status != JobStatus::Succeeded) {
            return Step::Train;
        }
        if !training.stages.is_empty() {
            return Step::Compare;
        }
        match training.unready() {
            Some(Unready::Pictures(_)) => Step::Pictures,
            Some(Unready::Texts(_) | Unready::Trigger) => Step::Texts,
            None => Step::Train,
        }
    }

    fn close_training(&mut self, effects: &mut Vec<Effect>) {
        self.save_training(effects);
        let Some(open) = self.training.open.take() else { return };
        if open.creating && open.has_changes() {
            self.training.left = Some(open.wanted());
        }
        if open.import.is_busy() {
            let left = open.import.left();
            let pictures =
                if left == 1 { "1 picture was" } else { &format!("{left} pictures were") };
            let text = format!("{pictures} not added yet when you left {}.", open.now.name);
            self.notify(NoticeLevel::Warning, text);
        }
    }

    fn show_training_step(&mut self, step: Step, effects: &mut Vec<Effect>) {
        self.save_training(effects);
        let Some(open) = &mut self.training.open else { return };
        (open.step, open.large) = (step, None);
        self.menu = None;
        let top = crate::state::studio::STEP_HEIGHT * step as usize as f32;
        effects.extend([
            Effect::ScrollTo(List::TrainingSteps, top),
            Effect::ScrollTo(List::TrainingPictures, 0.0),
        ]);
    }

    fn training_next(&mut self, effects: &mut Vec<Effect>) {
        let Some((main, None)) = self.training_main() else { return };
        match main {
            Main::Show(step) => self.show_training_step(step, effects),
            Main::Describe(_) => self.describe_pictures(false, effects),
            Main::Start => self.start_training(effects),
            // Too important for a key that is pressed again and again.
            Main::Pause(_) | Main::Keep(None) => {}
            Main::GoOn(id) => self.go_on(id, effects),
            Main::Test => self.update_training(Message::Test, effects),
            Main::Keep(Some(stage)) => self.keep(stage, effects),
            Main::Use(stage) => self.use_stage(stage, effects),
        }
    }

    // --- Pictures ---

    pub(in crate::state) fn import_for_training(
        &mut self,
        files: Vec<std::path::PathBuf>,
        effects: &mut Vec<Effect>,
    ) {
        if self.training.open.is_none() {
            self.new_training(effects);
        }
        self.show_trainings(effects);
        let Some(open) = &mut self.training.open else { return };
        open.import.add(files);
        if open.step != Step::Pictures {
            self.show_training_step(Step::Pictures, effects);
        }
        self.read_pictures(effects);
    }

    fn read_pictures(&mut self, effects: &mut Vec<Effect>) {
        if let Some(open) = &mut self.training.open {
            let files = open.import.next();
            if !files.is_empty() {
                effects.push(Effect::ImportForTraining(open.visit, files));
            }
        }
    }

    /// Pictures of the library that can be learned from.
    pub fn usable_for_training(&self, jobs: &[JobId]) -> Vec<JobId> {
        let is_picture = |job: &&Job| matches!(what(job), Some(What::Picture | What::CutOut));
        let jobs = jobs.iter().filter_map(|id| self.jobs.get(*id));
        jobs.filter(is_picture).map(|job| job.id).collect()
    }

    /// Asks which training the pictures are for, if there is a choice.
    pub(in crate::state) fn use_for_training(&mut self, jobs: &[JobId], effects: &mut Vec<Effect>) {
        let jobs = self.usable_for_training(jobs);
        if jobs.is_empty() {
            return;
        }
        self.save_training(effects);
        if self.training.list.is_empty() && self.training.open.is_none() {
            self.take_for_training(None, &jobs, effects);
        } else {
            self.ask(Dialog::ForTraining(jobs), effects);
        }
    }

    fn take_for_training(
        &mut self,
        training: Option<TrainingId>,
        jobs: &[JobId],
        effects: &mut Vec<Effect>,
    ) {
        self.dialog = None;
        match training {
            Some(id) => self.open_training(id, effects),
            None => self.new_training(effects),
        }
        let jobs = jobs.iter().filter_map(|id| self.jobs.get(*id));
        let files = jobs.filter_map(|job| self.output(job)).take(MOST_PICTURES + 1).collect();
        self.import_for_training(files, effects);
    }

    // --- Jobs ---

    /// Starts something that a training needs, with everything the user has changed until now.
    fn order(
        &mut self,
        spec: impl FnOnce(&Training) -> Option<JobSpec>,
        effects: &mut Vec<Effect>,
    ) {
        self.save_training(effects);
        let saved = self.training.open.as_ref().map(|open| &open.saved);
        let spec = saved.filter(|training| training.id != 0).and_then(spec);
        self.queue(spec.into_iter().collect(), effects);
    }

    pub(in crate::state) fn describe_pictures(&mut self, all: bool, effects: &mut Vec<Effect>) {
        let id = self.training.open.as_ref().map(|open| open.now.id);
        if id.is_some_and(|id| self.describing(id).is_none()) {
            self.order(|training| training.describe(all), effects);
        }
    }

    fn start_training(&mut self, effects: &mut Vec<Effect>) {
        let id = self.training.open.as_ref().map(|open| open.now.id);
        let run = id.and_then(|id| self.newest_run(id));
        if run.is_none_or(|run| run.status.is_finished()) {
            self.order(Training::train, effects);
        }
    }

    pub(in crate::state) fn go_on(&mut self, run: JobId, effects: &mut Vec<Effect>) {
        if matches!(self.engine, EngineState::Stopped | EngineState::Failed { .. }) {
            effects.push(Effect::Send(Command::StartEngine));
        }
        effects.push(Effect::Send(Command::Retry { job: run, low_memory: false }));
    }

    // --- Comparing and keeping ---

    fn show_large(&mut self, job: Option<JobId>) {
        self.zoom = Default::default();
        if let Some(open) = &mut self.training.open {
            open.large = job;
        }
    }

    /// Next to the same picture without the LoRA, which always stands on the left.
    fn compare_test(&mut self, id: JobId) {
        let Some(shown) = self.jobs.get(id) else { return };
        let versions = self.versions();
        let is_done = |job: &&Job| job.status == JobStatus::Succeeded;
        let row = |row| self.test_cells(row, &versions).into_iter().flatten().filter(is_done);
        let rows: Vec<Vec<&Job>> = self.test_rows().iter().map(|it| row(it).collect()).collect();
        let (same, others): (Vec<_>, Vec<_>) =
            rows.iter().partition(|row| row.iter().any(|job| job.id == id));
        let all: Vec<&Job> = same.into_iter().chain(others).flatten().copied().collect();
        let is_plain = self.version_of(shown).is_none();
        let other = all.iter().find(|job| self.version_of(job).is_none() != is_plain);
        let other = other.or(all.iter().find(|job| job.id != id));
        let shots = other.and_then(|job| self.test_shot(job)).zip(self.test_shot(shown));
        let Some((other, shown)) = shots else { return };
        let (before, after) = if is_plain { (shown, other) } else { (other, shown) };
        let among = all.iter().map(|job| job.id).collect();
        self.compare = Some(Compare { among: Some(among), ..Compare::new(before, after) });
    }

    fn keep(&mut self, stage: Stage, effects: &mut Vec<Effect>) {
        self.save_training(effects);
        let preview = self.preview_of(stage);
        let Some(open) = &mut self.training.open else { return };
        if open.keeping.is_none() {
            open.keeping = Some(stage);
            let training = open.now.id;
            effects.push(Effect::Send(Command::KeepStage { training, stage, preview }));
        }
    }

    fn use_stage(&mut self, stage: Stage, effects: &mut Vec<Effect>) {
        let Some(file) = self.kept_file(stage).map(str::to_owned) else { return };
        let own = self.training.open.as_ref().map(|open| open.now.trigger.trim().to_owned());
        let addon = self.known().addon(AddonKind::Lora, &file);
        let word = addon.and_then(|addon| addon.trigger_words.first().cloned()).or(own);
        self.edit(create::Message::Model(Base::ZImage));
        let index = self.create.loras.iter().position(|row| row.file == file);
        match index {
            Some(index) if !self.create.loras[index].on => {
                self.edit(create::Message::ToggleLora(index));
            }
            Some(_) => {}
            None => self.edit(create::Message::AddLora(file)),
        }
        if let Some(word) = word.filter(|word| !word.is_empty())
            && !self.create.prompt_text().to_lowercase().contains(&word.to_lowercase())
        {
            self.edit(create::Message::Insert(word));
        }
        self.go(Page::Create, effects);
    }

    // --- What the backend reports ---

    pub(in crate::state) fn restore_trainings(&mut self, trainings: Vec<Training>) {
        self.training = super::Trainings { list: trainings, ..Default::default() };
    }

    pub(in crate::state) fn training_changed(&mut self, new: Training, effects: &mut Vec<Effect>) {
        let is_new = self.training.get(new.id).is_none();
        if let Some(left) = self.training.left.take_if(|_| is_new) {
            let left = Training { id: new.id, ..left };
            effects.push(Effect::Send(Command::SaveTraining(left)));
        } else if let Some(open) = &mut self.training.open
            && (open.now.id == new.id || (open.creating && is_new))
        {
            let created = open.now.id == 0;
            open.hear(&new);
            // What was typed while the training was created.
            if created {
                self.changed(effects);
            }
        }
        self.training.put(new);
    }

    pub(in crate::state) fn training_removed(&mut self, id: TrainingId) {
        self.training.list.retain(|training| training.id != id);
        self.training.news.remove(&id);
        if self.training.open.as_ref().is_some_and(|open| open.now.id == id) {
            self.training.open = None;
        }
    }

    pub(in crate::state) fn delete_training(&mut self, id: TrainingId, effects: &mut Vec<Effect>) {
        // Closed at once, so that nothing saves it again.
        self.training.open.take_if(|open| open.now.id == id);
        effects.push(Effect::Send(Command::DeleteTraining(id)));
    }

    pub(in crate::state) fn training_progress(&mut self, progress: &Progress) {
        let run = self.jobs.get(progress.job).filter(|job| is_run(job));
        // Other parts of the work count their own steps.
        let steps = run.map(|job| trained_with(job).steps);
        let Some((step, _)) = progress.step.filter(|(_, of)| Some(*of) == steps) else { return };
        let now = (step, self.now);
        let begin = Pace { from: now, at: now, lasts: true };
        let pace = self.training.paces.entry(progress.job).or_insert(begin);
        if pace.lasts && step >= pace.at.0 {
            pace.at = now;
        } else {
            *pace = begin;
        }
    }

    /// Call for every job that was added or has changed. `before` is the state it had.
    pub(in crate::state) fn training_job_changed(
        &mut self,
        id: JobId,
        before: Option<JobStatus>,
        effects: &mut Vec<Effect>,
    ) {
        let Some(job) = self.jobs.get(id).filter(|job| job.spec.workflow == TRAIN) else { return };
        let (status, Some(training)) = (job.status, job.spec.training) else { return };
        if status != JobStatus::Running
            && let Some(pace) = self.training.paces.get_mut(&id)
        {
            pace.lasts = false;
        }
        let ended = before.is_some_and(|before| !before.is_finished())
            && matches!(status, JobStatus::Succeeded | JobStatus::Failed);
        if !ended {
            return;
        }
        // Nobody watches a training until it is done.
        effects.push(Effect::RequestAttention);
        let name = crate::format::plain(&job.spec.title, NAME_LENGTH);
        self.training.news.insert(training);
        let is_visible = self.visible_training().is_some_and(|open| open.now.id == training);
        if !is_visible {
            let (level, text) = match status {
                JobStatus::Succeeded => (
                    NoticeLevel::Info,
                    format!("{name} is trained. Compare its versions on the LoRAs page."),
                ),
                _ => (
                    NoticeLevel::Warning,
                    format!("The training of {name} has stopped. See the LoRAs page."),
                ),
            };
            self.notify(level, text);
        }
        if let Some(open) = &mut self.training.open
            && open.now.id == training
            && status == JobStatus::Succeeded
        {
            open.run = None;
            if open.step == Step::Train {
                open.step = Step::Compare;
            }
        }
    }

    pub(in crate::state) fn training_forget(&mut self, id: JobId) {
        self.training.paces.remove(&id);
        if let Some(open) = &mut self.training.open {
            open.large.take_if(|large| *large == id);
            open.run.take_if(|run| *run == id);
        }
    }

    /// Looking at a training takes its mark away.
    pub(in crate::state) fn see_training(&mut self) {
        if let Some(id) = self.visible_training().map(|open| open.now.id) {
            self.training.news.remove(&id);
        }
    }

    // --- Keys ---

    pub(in crate::state) fn press_in_training(&mut self, press: Press) {
        let Some(large) = self.visible_training().and_then(|open| open.large) else { return };
        let versions = self.versions();
        let rows = self.test_rows();
        let cells: Vec<Vec<Option<JobId>>> = rows
            .iter()
            .map(|row| {
                let done = |job: &Job| (job.status == JobStatus::Succeeded).then_some(job.id);
                self.test_cells(row, &versions).into_iter().map(|job| job.and_then(done)).collect()
            })
            .collect();
        let find = |row: &Vec<Option<JobId>>| row.iter().position(|id| *id == Some(large));
        let place = cells.iter().enumerate().find_map(|(row, ids)| Some((row, find(ids)?)));
        let Some((row, column)) = place else { return };
        let to = match press {
            Press::Left => cells[row][..column].iter().rev().flatten().next(),
            Press::Right => cells[row][column + 1..].iter().flatten().next(),
            Press::Up => cells[..row].iter().rev().find_map(|ids| ids[column].as_ref()),
            Press::Down => cells[row + 1..].iter().find_map(|ids| ids[column].as_ref()),
            other => return self.press_zoom(other),
        };
        if let Some(id) = to.copied() {
            self.show_large(Some(id));
        }
    }

    /// Closes what is open inside of a training. The training itself stays open.
    pub(in crate::state) fn escape_in_training(&mut self) {
        self.show_large(None);
    }
}
