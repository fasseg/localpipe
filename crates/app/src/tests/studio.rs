//! The way from words to a 3D model in a game engine.

use iced::event;
use iced::keyboard::key::Named;
use iced::keyboard::{self, Modifiers};
use lp_core::api::{Export, Notice, NoticeLevel, Progress};
use lp_core::rig::RIG;
use lp_core::{ExportProfile, ParamValue};
use std::path::PathBuf;

use super::*;
use crate::app::shortcut;
use crate::demo::{Object, Part};
use crate::state::actions::{Action, On};
use crate::state::create::{Measured, Message as Words, Source};
use crate::state::export::{self, ExportState};
use crate::state::library::{self, Show};
use crate::state::studio::prepare::{self, Collision};
use crate::state::studio::shape::{self, Quality as Level};
use crate::state::studio::{Blocked, From, Look, Message as Edit, ModelNext, Seen, Step};
use crate::state::{Dialog, Page};

pub const GOOD: Seen = Seen { size: (1024, 1024), transparent: true, cut_off: false, empty: false };
const PHOTO: Seen = Seen { size: (1024, 1024), transparent: false, cut_off: false, empty: false };

fn text(value: &str) -> ParamValue {
    ParamValue::Text(value.into())
}

/// Plays the backend for jobs of the 3D page.
impl Ui {
    pub fn edit(&mut self, message: Edit) -> Vec<Effect> {
        self.send(Message::Studio(message))
    }

    pub fn next(&mut self) -> Vec<Effect> {
        self.edit(Edit::Next)
    }

    /// Accepts everything that was enqueued and returns the ids.
    pub fn accept(&mut self, effects: Vec<Effect>) -> Vec<JobId> {
        let next = self.state.jobs.iter().map(|job| job.id).max().unwrap_or(0) + 1;
        let specs = enqueued(effects).into_iter().zip(next..);
        specs
            .map(|(spec, id)| {
                self.event(Event::Job(job(id, JobStatus::Queued, spec)));
                id
            })
            .collect()
    }

    pub fn finish(&mut self, id: JobId) -> Vec<Effect> {
        let spec = self.state.jobs.get(id).unwrap().spec.clone();
        self.event(Event::Job(asset_job(id, JobStatus::Succeeded, spec)))
    }

    pub fn see(&mut self, path: &str, seen: Option<Seen>) -> Vec<Effect> {
        self.edit(Edit::Inspected(path.into(), seen))
    }

    /// Enqueues with the main button and lets the job finish.
    pub fn make(&mut self) -> JobId {
        let effects = self.next();
        let ids = self.accept(effects);
        assert_eq!(ids.len(), 1, "blocked by {:?}", self.state.studio_blocked());
        self.finish(ids[0]);
        ids[0]
    }
}

/// Like [`job`], with the kind of file that its workflow makes.
pub fn asset_job(id: JobId, status: JobStatus, spec: JobSpec) -> Job {
    let on_cpu = ["prepare_model", RIG].contains(&spec.workflow.as_str());
    let solid = spec.workflow.contains("3d") || on_cpu;
    let mut job = job(id, status, spec);
    if solid && status == JobStatus::Succeeded {
        job.outputs = vec![format!("models/{id}.glb").into()];
    }
    job
}

pub fn asset_spec(workflow: &str, title: &str, params: &[(&str, ParamValue)]) -> JobSpec {
    JobSpec {
        workflow: workflow.into(),
        title: title.into(),
        params: params.iter().map(|(name, value)| ((*name).into(), value.clone())).collect(),
        loras: Vec::new(),
        low_memory: false,
        written_prompt: Some(title.into()),
        preset: Some("prop".into()),
        agent: None,
        training: None,
    }
}

/// A picture, its cut-out, a draft, a full version and one that is ready for games: jobs 1 to 5.
pub fn lantern() -> Vec<Job> {
    object("Old iron lantern with a wooden handle", prepare::Kind::Prop)
}

/// The same for an object of any kind.
pub fn object(title: &str, kind: prepare::Kind) -> Vec<Job> {
    let mut picture = spec(title, (1024, 1024), 11);
    picture.written_prompt = Some(title.into());
    let cut_out = asset_spec("cut_out", title, &[("image", text("images/1.png"))]);
    let model = |quality| {
        let mut form = shape::Shape::default();
        form.seeds = ["5", "6", "7"].map(str::to_owned);
        form.set_quality(quality);
        let mut spec = asset_spec(form.workflow(), title, &[]);
        spec.params = form.params("images/2.png").unwrap();
        spec
    };
    let mut ready = asset_spec("prepare_model", title, &[]);
    let form = prepare::Prepare::usual(kind, title);
    ready.params = form.params("models/4.glb").unwrap();
    let mut specs = [picture, cut_out, model(Level::Draft), model(Level::Standard), ready];
    specs.iter_mut().for_each(|spec| spec.preset = Some(kind.preset().into()));
    let jobs = specs.into_iter().zip([1, 2, 3, 4, 5]);
    jobs.map(|(spec, id)| asset_job(id, JobStatus::Succeeded, spec)).rev().collect()
}

/// Everything is installed, and the 3D page is open.
pub fn studio(jobs: Vec<Job>) -> Ui {
    let mut ui = Ui::complete(jobs);
    ui.send(Message::Go(Page::Studio));
    ui
}

/// The jobs up to `last`, as if the app had been closed after it.
pub fn studio_after(last: JobId) -> Ui {
    let jobs = lantern().into_iter().filter(|job| job.id <= last).collect();
    let mut ui = studio(jobs);
    for path in ["images/1.png", "images/2.png"] {
        ui.see(path, Some(if path == "images/1.png" { PHOTO } else { GOOD }));
    }
    ui
}

pub fn step(ui: &Ui) -> Step {
    ui.state.studio.step
}

/// The added words are always the same, so they must not look like an earlier description.
#[test]
fn the_words_that_are_added_for_3d_can_be_seen() {
    let mut ui = studio(Vec::new());
    ui.edit(Edit::Kind(prepare::Kind::Character));
    ui.edit(Edit::Words(Words::Example("a woman")));
    assert!(ui.shows("Only the character. A pose with stretched out arms"));
    ui.click("Show full text");
    let spec = enqueued(ui.send(Message::Generate)).remove(0);
    let ParamValue::Text(full) = &spec.params["prompt"] else { panic!() };
    assert!(full.contains("a woman") && full.contains("T-pose"), "{full}");
    assert!(ui.shows(full));
}

#[test]
fn a_description_becomes_a_model_in_a_game_engine() {
    let mut ui = studio(Vec::new());
    assert_eq!(step(&ui), Step::Picture);
    assert!(ui.shows("Describe the object to start"));
    ui.edit(Edit::Words(Words::Example("a rusty lantern")));
    let effects = ui.send(Message::Generate);
    let specs = enqueued(effects);
    assert_eq!(specs.len(), 4);
    for spec in &specs {
        assert_eq!(spec.preset.as_deref(), Some("prop"));
        assert_eq!(spec.written_prompt.as_deref(), Some("a rusty lantern"));
    }
    assert!(ui.next().is_empty(), "a double click must not start it twice");
    for (id, spec) in (1..).zip(specs) {
        ui.event(Event::Job(job(id, JobStatus::Queued, spec)));
    }
    assert_eq!(ui.state.studio_batch().len(), 4);
    (1..=4).for_each(|id| drop(ui.finish(id)));
    assert!(ui.shows("Click the picture that you like best"));

    // The cut-out starts by itself.
    ui.edit(Edit::Pick(3));
    assert_eq!(step(&ui), Step::CutOut);
    let effects = ui.see("images/3.png", Some(PHOTO));
    let cut_out = ui.accept(effects)[0];
    let spec = &ui.state.jobs.get(cut_out).unwrap().spec;
    assert_eq!((spec.workflow.as_str(), &spec.params["image"]), ("cut_out", &text("images/3.png")));
    ui.finish(cut_out);
    ui.see("images/5.png", Some(GOOD));

    assert_eq!(step(&ui), Step::Model);
    assert!(ui.shows("Make a draft"));
    let draft = ui.make();
    assert_eq!(ui.state.studio.shown, Some(draft));
    assert_eq!(ui.state.studio.shape.quality, Level::Standard);
    assert!(ui.shows("Make it in full quality"));
    let full = ui.make();
    let params = |id| ui.state.jobs.get(id).unwrap().spec.params.clone();
    for seed in ["structure_seed", "shape_seed", "texture_seed"] {
        assert_eq!(params(draft)[seed], params(full)[seed], "{seed}");
    }
    assert_eq!(ui.state.studio.shown, Some(full));

    assert_eq!(ui.state.studio_model_next(), ModelNext::Continue);
    ui.next();
    assert_eq!(step(&ui), Step::Prepare);
    assert_eq!(ui.state.studio.prepare.name, "a_rusty_lantern");
    let ready = ui.make();
    assert_eq!(ui.state.studio.shown, Some(ready));
    ui.next();
    assert_eq!(step(&ui), Step::Export);

    // Without a folder, the button asks for one.
    assert!(matches!(ui.next()[..], [Effect::PickFolder(None)]));
    ui.send(Message::Export(export::Message::FolderPicked("/home/me/game".into())));
    ui.send(Message::Export(export::Message::Profile(ExportProfile::Unreal)));
    let sent = commands(ui.next());
    let folder = PathBuf::from("/home/me/game");
    let command = |replace| Command::Export {
        job: ready,
        profile: ExportProfile::Unreal,
        folder: folder.clone(),
        movements: Vec::new(),
        replace,
    };
    assert_eq!(sent, [command(false)]);
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Exporting));

    let answer = |result| Event::Exported { job: ready, profile: ExportProfile::Unreal, result };
    let target = folder.join("a_rusty_lantern_unreal");
    ui.event(answer(Export::Exists(target.clone())));
    assert_eq!(ui.state.dialog, Some(Dialog::ReplaceExport(target.clone())));
    assert_eq!(commands(ui.send(Message::Confirm)), [command(true)]);
    ui.event(answer(Export::Done { folder: target.clone(), files: vec![target.join("a.fbx")] }));
    assert!(ui.shows("1 file in a_rusty_lantern_unreal"));
    let effects = ui.click("Open folder");
    assert!(matches!(&effects[..], [Effect::OpenFolder(opened)] if *opened == target));
}

#[test]
fn all_parameters_of_the_templates_are_sent() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../workflows");
    let all = shape::Sculptor::ALL.into_iter().flat_map(|s| Level::ALL.map(|quality| (s, quality)));
    for (sculptor, quality) in all {
        let mut form = shape::Shape { sculptor, ..shape::Shape::default() };
        form.set_quality(quality);
        let sent: Vec<String> = form.params("a.png").unwrap().into_keys().collect();
        let file = root.join(format!("{}.json", form.workflow()));
        let template: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let mut known: Vec<&String> = template["params"].as_object().unwrap().keys().collect();
        known.retain(|name| *name != "unet");
        known.sort();
        assert_eq!(sent.iter().collect::<Vec<_>>(), known, "{sculptor:?} {quality:?}");
    }
}

#[test]
fn another_model_can_make_the_same_object() {
    use shape::{Message as Change, Sculptor};
    let mut ui = studio_after(4);
    ui.edit(Edit::Shape(Change::Sculptor(Sculptor::Pixal)));
    ui.edit(Edit::Shape(Change::Quality(Level::Standard)));
    assert!(ui.shows("Make it with Pixal3D") && ui.shows("closer to the picture"));
    let effects = ui.next();
    let id = ui.accept(effects)[0];
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    assert_eq!(spec.workflow, "image_to_3d_pixal");
    // The same settings and seeds, so that both can be compared.
    assert_eq!(spec.params, ui.state.jobs.get(4).unwrap().spec.params);
    ui.finish(id);
    assert_eq!(ui.state.studio.shown, Some(id));
    assert_eq!(ui.state.studio_model_next(), ModelNext::Continue);

    // Variations stay with the model that made the original.
    let sent = enqueued(ui.edit(Edit::AnotherTexture));
    assert_eq!(sent[0].workflow, "image_to_3d_pixal");

    // Going back shows what TRELLIS.2 has made before.
    let mut ui = studio_after(4);
    ui.edit(Edit::Shape(Change::Sculptor(Sculptor::Pixal)));
    ui.edit(Edit::Shape(Change::Sculptor(Sculptor::Trellis)));
    assert_eq!(ui.state.studio_model_next(), ModelNext::Continue);
}

#[test]
fn a_draft_after_a_failure_keeps_its_model() {
    use shape::{Message as Change, Sculptor};
    let mut ui = studio_after(2);
    ui.edit(Edit::Shape(Change::Sculptor(Sculptor::Pixal)));
    ui.edit(Edit::Shape(Change::Quality(Level::Fine)));
    let effects = ui.next();
    let id = ui.accept(effects)[0];
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    ui.event(Event::Job(failed(id, ErrorKind::OutOfMemory, spec)));
    let sent = enqueued(ui.click("Make a draft instead"));
    assert_eq!(sent[0].workflow, "image_to_3d_pixal_draft");
}

#[test]
fn work_continues_after_a_restart_from_every_step() {
    let ui = studio_after(1);
    assert_eq!((step(&ui), ui.state.studio_batch().len()), (Step::Picture, 1));
    assert_eq!(ui.state.studio.words.prompt_text(), "Old iron lantern with a wooden handle");

    let ui = studio_after(2);
    assert_eq!((step(&ui), ui.state.studio_blocked()), (Step::Model, None));
    assert_eq!(ui.state.studio.shape.quality, Level::Draft);

    let ui = studio_after(3);
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Model, Some(3)));
    assert_eq!(ui.state.studio.shape.seeds, ["5", "6", "7"]);
    assert!(ui.shows("Make it in full quality"));

    let ui = studio_after(4);
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Model, Some(4)));
    assert_eq!(ui.state.studio_model_next(), ModelNext::Continue);

    let ui = studio_after(5);
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Prepare, Some(5)));
    assert_eq!(ui.state.studio.model, Some(4));
    assert_eq!(ui.state.studio_prepare_next(), ModelNext::Continue);
    assert_eq!(ui.state.studio.prepare.collision, Collision::Hull);
}

#[test]
fn a_job_that_ran_while_the_app_was_closed_is_shown() {
    let mut jobs = lantern();
    jobs.retain(|job| job.id <= 3);
    jobs[0].status = JobStatus::Running;
    jobs[0].outputs.clear();
    let mut ui = studio(jobs);
    ui.see("images/2.png", Some(GOOD));
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Model, None));
    assert_eq!(ui.state.studio_progress().unwrap().id, 3);
    ui.finish(3);
    assert_eq!(ui.state.studio.shown, Some(3));
}

#[test]
fn looking_at_an_old_job_starts_nothing() {
    let mut ui = studio_after(5);
    ui.edit(Edit::New);
    assert_eq!((step(&ui), &ui.state.studio.picture), (Step::Picture, &None));
    let mut effects = ui.edit(Edit::Open(2));
    effects.extend(ui.see("images/1.png", Some(PHOTO)));
    effects.extend(ui.see("images/2.png", Some(Seen { cut_off: true, ..GOOD })));
    assert!(commands(effects).is_empty());
    assert_eq!(step(&ui), Step::Model);
}

#[test]
fn versions_of_one_object_keep_the_camera_and_the_step() {
    let mut ui = studio_after(5);
    ui.edit(Edit::Show(Step::Model));
    ui.edit(Edit::Open(3));
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Model, Some(3)));
    ui.edit(Edit::Open(4));
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Model, Some(4)));
    ui.edit(Edit::Open(5));
    ui.edit(Edit::Show(Step::Export));
    assert_eq!(step(&ui), Step::Export);
    // The draft has no version for games, so there is nothing to export.
    ui.edit(Edit::Open(3));
    assert_eq!(step(&ui), Step::Model);
}

#[test]
fn variations_change_only_their_own_seeds() {
    let mut ui = studio_after(4);
    let sent = enqueued(ui.edit(Edit::AnotherTexture));
    let old = ui.state.jobs.get(4).unwrap().spec.clone();
    let changed = |new: &JobSpec| -> Vec<String> {
        let differs = |(name, value): &(&String, &ParamValue)| old.params[*name] != **value;
        new.params.iter().filter(differs).map(|(name, _)| name.clone()).collect()
    };
    assert_eq!((sent.len(), sent[0].workflow.as_str()), (1, "image_to_3d"));
    assert_eq!(changed(&sent[0]), ["texture_seed"]);

    let mut ui = studio_after(4);
    let sent = enqueued(ui.edit(Edit::AnotherShape));
    assert_eq!(changed(&sent[0]), ["shape_seed", "structure_seed"]);
}

#[test]
fn a_version_that_exists_is_shown_instead_of_made_again() {
    let mut ui = studio_after(4);
    ui.edit(Edit::Open(3));
    assert_eq!(ui.state.studio_model_next(), ModelNext::Show(4));
    assert!(ui.shows("Show this version"));
    assert!(commands(ui.next()).is_empty());
    assert_eq!(ui.state.studio.shown, Some(4));
    ui.edit(Edit::Shape(shape::Message::Faces(75_000)));
    assert_eq!(ui.state.studio_model_next(), ModelNext::Make);
}

#[test]
fn pictures_that_are_transparent_already_are_not_cut_out() {
    let mut ui = studio(Vec::new());
    ui.edit(Edit::From(From::Picture));
    let effects = ui.send(Message::Dropped("/tmp/lantern.png".into()));
    assert!(effects.iter().any(|effect| matches!(effect, Effect::ImportObject(_))));
    assert!(ui.state.studio.importing);
    let size = Measured::Known(1024, 1024);
    let source = Source { path: "inputs/ab.png".into(), size };
    ui.edit(Edit::Imported(Ok(("lantern".into(), source))));
    let effects = ui.see("inputs/ab.png", Some(GOOD));
    assert!(commands(effects).is_empty());
    assert_eq!((step(&ui), ui.state.studio.title.as_str()), (Step::Model, "lantern"));
    let draft = ui.make();
    let made = &ui.state.jobs.get(draft).unwrap().spec;
    assert_eq!(
        (made.params["image"].clone(), made.title.as_str()),
        (text("inputs/ab.png"), "lantern")
    );
}

#[test]
fn unsuitable_pictures_are_explained_before_anything_starts() {
    let small = Seen { size: (300, 300), ..PHOTO };
    let long = Seen { size: (4000, 600), ..PHOTO };
    let tiny = Seen { size: (40, 40), ..PHOTO };
    for (seen, words) in [(small, "is small"), (long, "long and narrow"), (tiny, "far too small")] {
        let mut ui = studio(Vec::new());
        ui.edit(Edit::Imported(Ok((
            "thing".into(),
            Source { path: "inputs/ab.png".into(), size: Measured::Pending },
        ))));
        assert!(commands(ui.see("inputs/ab.png", Some(seen))).is_empty());
        assert_eq!(step(&ui), Step::Picture);
        assert!(ui.shows(words), "{words}");
        let sent = enqueued(ui.next());
        assert_eq!(sent.len(), usize::from(seen != tiny), "{words}");
    }
    let mut ui = studio(Vec::new());
    ui.edit(Edit::Imported(Err("notes.txt is not a picture".into())));
    assert!(ui.shows("notes.txt is not a picture") && !ui.state.studio.importing);
}

#[test]
fn a_cut_object_is_pointed_out() {
    let start = || {
        let mut ui = studio(Vec::new());
        let mut picture = spec("a tree", (1024, 1024), 3);
        picture.preset = None;
        ui.event(Event::Job(job(1, JobStatus::Succeeded, picture)));
        ui.edit(Edit::Pick(1));
        let effects = ui.see("images/1.png", Some(PHOTO));
        let id = ui.accept(effects)[0];
        ui.finish(id);
        ui
    };
    let mut ui = start();
    ui.see("images/2.png", Some(Seen { cut_off: true, ..GOOD }));
    assert_eq!(step(&ui), Step::CutOut);
    assert!(ui.shows("touches the edge"));
    ui.click("Continue anyway");
    assert_eq!(step(&ui), Step::Model);

    let mut ui = start();
    ui.see("images/2.png", Some(Seen { empty: true, ..GOOD }));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::NothingLeft));
    ui.click("Choose another picture");
    assert_eq!(step(&ui), Step::Picture);
}

#[test]
fn missing_models_are_offered_where_they_are_needed() {
    let mut ui = Ui::ready(Vec::new());
    ui.send(Message::Go(Page::Studio));
    ui.event(Event::Job(job(1, JobStatus::Succeeded, spec("a tree", (1024, 1024), 3))));
    ui.edit(Edit::Pick(1));
    assert!(commands(ui.see("images/1.png", Some(PHOTO))).is_empty());
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Models("cut_out")));
    let wanted = |ui: &mut Ui| commands(ui.send(Message::DownloadMissing));
    assert_eq!(wanted(&mut ui), [Command::DownloadModel("birefnet".into())]);

    ui.event(Event::Model { id: "birefnet".into(), state: ModelState::Installed });
    let id = {
        let effects = ui.next();
        ui.accept(effects)[0]
    };
    ui.finish(id);
    ui.see("images/2.png", Some(GOOD));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Models("image_to_3d_draft")));
    assert_eq!(wanted(&mut ui), [Command::DownloadModel("trellis2-int8".into())]);

    ui.event(Event::Model { id: "trellis2-int8".into(), state: ModelState::Installed });
    assert_eq!(ui.state.studio_blocked(), None);
    ui.edit(Edit::Shape(shape::Message::Sculptor(shape::Sculptor::Pixal)));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Models("image_to_3d_pixal_draft")));
    assert_eq!(wanted(&mut ui), [Command::DownloadModel("pixal3d-int8".into())]);
}

#[test]
fn missing_tools_lead_to_the_setup() {
    let mut ui = studio_after(4);
    ui.next();
    ui.event(Event::Tools(false));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Tools));
    assert_eq!(commands(ui.click("Run the setup again")), [Command::RunSetup]);
    ui.event(Event::Setup(SetupState::Running { step: "Installing Blender".into() }));
    assert!(ui.shows("Installing Blender"));
    ui.event(Event::Setup(SetupState::Failed { message: "No connection.".into() }));
    assert!(ui.shows("No connection.") && ui.shows("Try again"));
    ui.event(Event::Setup(SetupState::Idle));
    ui.event(Event::Tools(true));
    assert_eq!(ui.state.studio_blocked(), None);

    // The setup stops the engine, so it asks while something is being made.
    ui.event(Event::Tools(false));
    ui.event(Event::Job(job(9, JobStatus::Running, spec("a fox", (64, 64), 1))));
    assert!(commands(ui.send(Message::RunSetup)).is_empty());
    assert_eq!(ui.state.dialog, Some(Dialog::RunSetup));
    assert_eq!(commands(ui.send(Message::Confirm)), [Command::RunSetup]);
}

#[test]
fn problems_can_be_solved_on_the_stage() {
    let mut ui = studio_after(3);
    let effects = ui.next();
    let id = ui.accept(effects)[0];
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    ui.event(Event::Job(failed(id, ErrorKind::OutOfMemory, spec.clone())));
    assert!(ui.shows("Not enough graphics memory"));
    assert!(!ui.shows("Retry with less memory"));
    ui.click("Back");
    assert!(ui.state.studio_failure().is_none());
    assert_eq!(ui.state.studio.shown, Some(3));

    // A full version that does not fit becomes a draft with the same seeds.
    let mut ui = studio_after(2);
    ui.edit(Edit::Shape(shape::Message::Quality(Level::Fine)));
    let effects = ui.next();
    let id = ui.accept(effects)[0];
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    ui.event(Event::Job(failed(id, ErrorKind::OutOfMemory, spec.clone())));
    let sent = enqueued(ui.click("Make a draft instead"));
    assert_eq!((sent.len(), sent[0].workflow.as_str()), (1, "image_to_3d_draft"));
    assert_eq!(sent[0].params["shape_seed"], spec.params["shape_seed"]);

    let mut ui = studio_after(3);
    let effects = ui.next();
    let id = ui.accept(effects)[0];
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    ui.event(Event::Job(failed(id, ErrorKind::EngineCrashed, spec)));
    let retry = Command::Retry { job: id, low_memory: false };
    assert_eq!(commands(ui.click("Try again")), [retry]);
}

#[test]
fn a_refused_job_can_be_sent_again() {
    let mut ui = studio_after(3);
    assert_eq!(enqueued(ui.next()).len(), 1);
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Working));
    let text = "The job could not be saved.".into();
    ui.event(Event::Notice(Notice { level: NoticeLevel::Error, text }));
    assert_eq!(ui.state.studio_blocked(), None);
}

#[test]
fn cancelling_returns_to_what_was_there() {
    let mut ui = studio_after(3);
    let effects = ui.next();
    let id = ui.accept(effects)[0];
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    ui.event(Event::Job(job(id, JobStatus::Running, spec.clone())));
    assert_eq!(commands(ui.click("Cancel")), [Command::Cancel(id)]);
    ui.event(Event::Job(job(id, JobStatus::Cancelled, spec)));
    assert_eq!((ui.state.studio.shown, ui.state.studio_blocked()), (Some(3), None));
    assert!(ui.state.studio_failure().is_none());

    let mut ui = studio(Vec::new());
    ui.edit(Edit::Words(Words::Example("a rusty lantern")));
    let effects = ui.next();
    let ids = ui.accept(effects);
    let all: Vec<Command> = ids.into_iter().map(Command::Cancel).collect();
    assert_eq!(commands(ui.edit(Edit::CancelPictures)), all);
}

#[test]
fn models_survive_the_pictures_they_came_from() {
    let mut ui = studio_after(5);
    ui.send(Message::Act(On { action: Action::Delete, job: 2 }));
    assert!(ui.shows("Something else was made from it"));
    ui.event(Event::JobRemoved(1));
    ui.event(Event::JobRemoved(2));
    assert_eq!(ui.state.studio.cut_out.as_ref().unwrap().look, Look::Missing);
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Prepare, Some(5)));
    ui.edit(Edit::Show(Step::Model));
    ui.edit(Edit::Shape(shape::Message::Faces(75_000)));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::CutOutMissing));

    // The same after a restart.
    let jobs = lantern().into_iter().filter(|job| job.id > 2).collect();
    let mut ui = studio(jobs);
    ui.see("images/2.png", None);
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Prepare, Some(5)));
    ui.edit(Edit::Show(Step::Prepare));
    ui.edit(Edit::Prepare(prepare::Message::Levels(2)));
    assert_eq!(enqueued(ui.next()).len(), 1, "preparing needs only the model");
}

#[test]
fn deleting_the_shown_version_shows_another_one() {
    let mut ui = studio_after(5);
    let effects = ui.event(Event::JobRemoved(5));
    assert!(effects.iter().any(|effect| {
        matches!(effect, Effect::DeleteCover(file) if file.ends_with("covers/5-5.png"))
    }));
    assert_eq!((ui.state.studio.shown, ui.state.studio.ready), (Some(4), None));
    ui.event(Event::JobRemoved(4));
    assert_eq!(ui.state.studio.shown, Some(3));
    ui.event(Event::JobRemoved(3));
    assert_eq!((ui.state.studio.shown, step(&ui)), (None, Step::Model));
}

#[test]
fn two_jobs_report_their_progress_side_by_side() {
    let mut ui = studio_after(4);
    let prepare = lantern().remove(0).spec;
    ui.event(Event::Job(job(7, JobStatus::Running, spec("a fox", (64, 64), 1))));
    ui.event(Event::Job(asset_job(8, JobStatus::Running, prepare)));
    let progress = |job, stage: &str| {
        Event::Progress(Progress { job, stage: stage.into(), step: Some((1, 5)), nodes: (1, 5) })
    };
    ui.event(progress(7, "Generate image"));
    ui.event(progress(8, "Simplify"));
    assert!(ui.shows("2 running"));
    assert!(ui.shows("Simplify") && ui.shows("Generate image"));
    let done = ui.state.jobs.get(8).unwrap().spec.clone();
    ui.event(Event::Job(asset_job(8, JobStatus::Succeeded, done)));
    assert!(ui.state.progress.contains_key(&7) && !ui.state.progress.contains_key(&8));
    assert_eq!(ui.state.studio.shown, Some(8));
    // The engine stays stopped for work that does not need it.
    ui.event(Event::Engine(EngineState::Stopped));
    ui.edit(Edit::Show(Step::Prepare));
    ui.edit(Edit::Prepare(prepare::Message::Levels(1)));
    assert!(matches!(commands(ui.next())[..], [Command::Enqueue(_)]));
}

#[test]
fn other_models_do_not_interrupt() {
    let mut ui = studio_after(4);
    ui.edit(Edit::AnotherTexture);
    let texture = JobSpec { ..ui.state.jobs.get(4).unwrap().spec.clone() };
    ui.event(Event::Job(asset_job(6, JobStatus::Running, texture)));
    // Looking at the draft in the meantime keeps it on the stage.
    ui.edit(Edit::Open(3));
    ui.finish(6);
    assert_eq!(ui.state.studio.shown, Some(3));
    assert!(ui.shows("is finished"));
}

#[test]
fn the_library_shows_and_filters_models() {
    let mut ui = studio_after(5);
    ui.send(Message::Go(Page::Library));
    assert_eq!(ui.state.library.shown.len(), 5);
    let show = |show| Message::Library(library::Message::Show(show));
    ui.send(show(Show::Models));
    assert_eq!(ui.state.library.shown, [5, 4, 3]);
    ui.send(show(Show::Pictures));
    assert_eq!(ui.state.library.shown, [2, 1]);
    ui.send(show(Show::All));
    ui.send(Message::Library(library::Message::Search("iron lantern".into())));
    assert_eq!(ui.state.library.shown.len(), 5);
    ui.send(Message::Library(library::Message::Click(3)));
    assert!(ui.shows("3D model, draft"));
    ui.click("Open in 3D");
    assert_eq!((ui.state.page, ui.state.studio.shown), (Page::Studio, Some(3)));
}

#[test]
fn pictures_everywhere_lead_to_3d() {
    let mut ui = studio(vec![job(1, JobStatus::Succeeded, spec("a tree", (1024, 1024), 3))]);
    ui.send(Message::Go(Page::Create));
    let act = |action| Message::Act(On { action, job: 1 });
    let sent = enqueued(ui.send(act(Action::RemoveBackground)));
    assert_eq!((sent.len(), sent[0].workflow.as_str()), (1, "cut_out"));
    assert_eq!(ui.state.page, Page::Create);
    let effects = ui.send(act(Action::Make3d));
    assert_eq!((ui.state.page, step(&ui)), (Page::Studio, Step::CutOut));
    assert!(effects.iter().any(|e| matches!(e, Effect::Inspect(path) if path == "images/1.png")));

    // Without the model for it, the download is offered.
    let mut ui = Ui::ready(vec![job(1, JobStatus::Succeeded, spec("a tree", (1024, 1024), 3))]);
    assert!(commands(ui.send(act(Action::RemoveBackground))).is_empty());
    assert_eq!(ui.state.dialog, Some(Dialog::NeedsModels("cut_out")));
}

#[test]
fn a_model_without_a_picture_shows_its_cut_out() {
    let ui = studio_after(3);
    let model = ui.state.jobs.get(3).unwrap();
    assert!(ui.state.small_picture(model).is_some());
    let file = ui.state.cover_file(model).unwrap();
    assert!(file.ends_with("runtime/cache/covers/3-3.png"));

    let mut ui = studio(Vec::new());
    ui.event(Event::Job(lantern().remove(3)));
    let loads: Vec<Key> = {
        let effects = ui.state.update(Message::Backend(vec![Event::Job(lantern().remove(2))]));
        effects
            .into_iter()
            .filter_map(|e| match e {
                Effect::LoadImage(key) => Some(key),
                _ => None,
            })
            .collect()
    };
    let cover = loads.iter().find(|key| matches!(key, Key::Cover { .. })).unwrap().clone();
    ui.send(Message::ImageLoaded(cover, None));
    assert!(ui.state.small_picture(ui.state.jobs.get(3).unwrap()).is_some());
}

#[test]
fn few_models_stay_in_memory() {
    let mut models = crate::state::studio::models::Models::default();
    let path = |n: u32| PathBuf::from(format!("{n}.glb"));
    let failed = || Err("no graphics card here".to_owned());
    assert_eq!(models.need(&[path(1), path(2)]), Some(path(1)));
    assert_eq!(models.need(&[path(1), path(2)]), None, "guesses wait");
    assert_eq!(models.need(&[path(3)]), Some(path(3)), "what the user wants does not");
    models.loaded(&path(1), failed());
    models.loaded(&path(3), failed());
    for n in 4..12 {
        assert_eq!(models.need(&[path(n)]), Some(path(n)));
        models.loaded(&path(n), failed());
    }
    assert_eq!(models.len(), 4);
    assert!(models.get(&path(3)).is_none() && models.get(&path(11)).is_some());
}

#[test]
fn damaged_models_are_explained() {
    let mut ui = studio_after(3);
    let path = ui.state.stage_path().unwrap();
    let reason = "The file of this 3D model is damaged. Make it again.";
    ui.edit(Edit::ModelLoaded(path.clone(), Err(reason.into())));
    assert!(ui.shows("This 3D model cannot be shown") && ui.shows(reason));
    assert_eq!(ui.state.studio_model_next(), ModelNext::Make);
    let effects = ui.click("Try again");
    assert!(matches!(&effects[..], [Effect::LoadModel(again)] if *again == path));
}

#[test]
fn the_page_works_without_a_mouse() {
    let key =
        |key, modifiers| shortcut(&keyboard::Key::Named(key), modifiers, event::Status::Ignored);
    let press = |ui: &mut Ui, named, modifiers| {
        let message = key(named, modifiers).unwrap();
        ui.send(message);
    };
    let mut ui = studio_after(5);
    press(&mut ui, Named::ArrowRight, Modifiers::empty());
    assert_eq!(ui.state.studio.shown, Some(4));
    press(&mut ui, Named::ArrowLeft, Modifiers::empty());
    assert_eq!(ui.state.studio.shown, Some(5));
    press(&mut ui, Named::Enter, Modifiers::CTRL);
    assert_eq!(step(&ui), Step::Export);
    // Shift turns models here and is ignored elsewhere.
    ui.send(Message::Go(Page::Library));
    ui.send(Message::Library(library::Message::Click(5)));
    press(&mut ui, Named::ArrowRight, Modifiers::SHIFT);
    assert_eq!(ui.state.library.selected, [4]);
}

#[test]
fn export_folders_are_checked() {
    let mut ui = studio_after(5);
    ui.next();
    ui.send(Message::Export(export::Message::Folder("games".into())));
    assert!(ui.shows("Enter the full path"));
    ui.send(Message::Export(export::Message::Folder("\"/home/me/My game\"".into())));
    assert_eq!(ui.state.export_folder(), Some("/home/me/My game".into()));
    ui.next();
    let (job, profile) = (5, ExportProfile::Godot);
    let result = Export::Failed("The files could not be written.".into());
    ui.event(Event::Exported { job, profile, result });
    assert!(matches!(&ui.state.exports.last.as_ref().unwrap().state, ExportState::Failed(_)));
    assert_eq!(ui.state.studio_blocked(), None);
}

#[test]
fn a_level_that_was_left_out_is_explained() {
    let mut ui = studio_after(5);
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("model.glb");
    let parts = [60, 40].map(|segments| Part { name: format!("a_LOD{}", 60 - segments), segments });
    std::fs::write(&file, Object::new(1).glb(1.0, true, false, &parts)).unwrap();
    let model = crate::effects::model::load(&file).unwrap();
    let levels = model.levels().len();
    let path = ui.state.stage_path().unwrap();
    ui.edit(Edit::ModelLoaded(path, Ok(model)));
    let note = format!("This model has {levels} of them.");
    assert!(ui.shows(&note));
    // With other settings it is about a model that does not exist yet.
    ui.edit(Edit::Prepare(prepare::Message::Levels(4)));
    assert!(!ui.shows(&note));
}

#[test]
fn triangles_are_chosen_or_typed() {
    let mut ui = studio_after(4);
    ui.edit(Edit::Next);
    ui.click("5K");
    assert_eq!(ui.state.studio.prepare.triangle_limit(), Some(5_000));
    let warning = "Below 1000, most objects lose their shape.";
    assert!(!ui.shows(warning));
    ui.edit(Edit::Prepare(prepare::Message::Triangles("800".into())));
    assert!(ui.shows(warning));
    assert_eq!(ui.state.studio_blocked(), None);
    ui.edit(Edit::Prepare(prepare::Message::Triangles("4 7".into())));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Triangles));
    assert!(ui.edit(Edit::Next).is_empty());
}

#[test]
fn objects_can_fit_a_grid() {
    let mut ui = studio_after(4);
    ui.edit(Edit::Next);
    ui.edit(Edit::Prepare(prepare::Message::Grid("0".into())));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Grid));
    ui.edit(Edit::Prepare(prepare::Message::Grid("0,5".into())));
    ui.edit(Edit::Prepare(prepare::Message::Pivot(prepare::Pivot::Corner)));
    assert_eq!(ui.state.studio_blocked(), None);
    let spec = enqueued(ui.edit(Edit::Next)).remove(0);
    assert_eq!(spec.params["grid"], ParamValue::Float(0.5));
    assert_eq!(spec.params["pivot"], ParamValue::Text("corner".into()));
}
