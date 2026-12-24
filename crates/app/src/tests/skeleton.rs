//! Characters: from the joints to a skeleton, its poses and the export.

use std::path::PathBuf;
use std::time::Duration;

use iced::event;
use iced::keyboard::{self, Modifiers};
use lp_core::api::Export;
use lp_core::movement::{Act, USUAL};
use lp_core::rig::{Joint, Joints, Pose, RIG};
use lp_core::{ExportProfile, Movement, ParamValue};
use lp_viewport::{Camera, Guess, JointEvent, Side};

use super::studio::{GOOD, asset_job, asset_spec, object, step, studio};
use super::*;
use crate::app::shortcut;
use crate::demo::Part;
use crate::state::actions::{Action, On};
use crate::state::export;
use crate::state::library::{self, Show};
use crate::state::studio::prepare::{self, Prepare};
use crate::state::studio::skeleton::{Bend, Message as Change, Skeleton};
use crate::state::studio::{Blocked, Look, Message as Edit, ModelNext, Step};
use crate::state::{Dialog, Page};

const TITLE: &str = "Knight in worn plate armour";
const UNUSUAL: &str = "Arms or legs could not be recognised";

/// Joints of the invented figure, which is 1.8 m high.
pub fn joints() -> Joints {
    let mut joints = Joints::new(|_| [0.0; 3]);
    for (joint, x, y, z) in [
        (Joint::Hips, 0.0, 0.55, 0.0),
        (Joint::Chest, 0.0, 0.73, 0.0),
        (Joint::Neck, 0.0, 0.82, 0.0),
        (Joint::Head, 0.0, 0.88, 0.0),
        (Joint::LeftShoulder, 0.11, 0.8, 0.0),
        (Joint::LeftElbow, 0.27, 0.8, 0.0),
        (Joint::LeftWrist, 0.42, 0.8, 0.0),
        (Joint::LeftHip, 0.058, 0.52, 0.0),
        (Joint::LeftKnee, 0.062, 0.28, 0.0),
        (Joint::LeftAnkle, 0.065, 0.05, 0.0),
        (Joint::LeftToes, 0.07, 0.02, 0.05),
    ] {
        joints.set_both(joint, [x * 1.8, y * 1.8, z * 1.8], 0.0);
    }
    joints
}

fn sure() -> Guess {
    Guess { joints: joints(), sure: true }
}

fn rigged(model: &str) -> JobSpec {
    let mut spec = asset_spec(RIG, TITLE, &[]);
    spec.preset = Some("character-sheet".into());
    let text = |value: &str| ParamValue::Text(value.into());
    let params = [
        ("model", text(model)),
        ("name", text("knight_in_worn_plate_armour")),
        ("joints", text(&joints().to_text())),
        ("softness", ParamValue::Float(0.15)),
    ];
    spec.params = params.map(|(name, value)| (name.to_owned(), value)).into();
    spec
}

/// Jobs 1 to 5 as for the lantern, and as job 6 the knight with a skeleton.
pub fn knight() -> Vec<Job> {
    let mut jobs = object(TITLE, prepare::Kind::Character);
    jobs.insert(0, asset_job(6, JobStatus::Succeeded, rigged("models/5.glb")));
    jobs
}

/// The jobs up to `last`, as if the app had been closed after it.
pub fn knight_after(last: JobId) -> Ui {
    let mut ui = studio(knight().into_iter().filter(|job| job.id <= last).collect());
    for path in ["images/1.png", "images/2.png"] {
        ui.see(path, Some(GOOD));
    }
    ui
}

impl Ui {
    fn change(&mut self, message: Change) -> Vec<Effect> {
        self.edit(Edit::Skeleton(message))
    }

    fn drag(&mut self, joint: Joint, place: [f32; 3]) {
        self.change(Change::Joint(JointEvent::Choose(Some(joint))));
        self.change(Change::Joint(JointEvent::Place(joint, place)));
        self.change(Change::Joint(JointEvent::Choose(Some(joint))));
    }

    fn path(&self, id: JobId) -> PathBuf {
        self.state.absolute(format!("models/{id}.glb"))
    }

    /// Puts an invented figure where the file of this job should be.
    pub fn load_figure(&mut self, id: JobId) -> Vec<Effect> {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("model.glb");
        let form = Prepare::from_job(self.state.jobs.get(id).unwrap());
        let levels = [90, 60, 40].into_iter().enumerate();
        let levels =
            levels.map(|(level, segments)| Part { name: format!("a_LOD{level}"), segments });
        let parts: Vec<Part> = levels.collect();
        let height = form.metres().unwrap() as f32;
        let thing = Thing::new(Some(prepare::Kind::Character), 11);
        let skeleton = self.state.jobs.get(id).unwrap().spec.params.get("joints");
        let glb = match skeleton {
            Some(ParamValue::Text(joints)) => {
                thing.rigged(1.8, true, &parts, &Joints::from_text(joints).unwrap(), 0.5)
            }
            _ => thing.glb(height, true, false, &parts),
        };
        std::fs::write(&file, glb).unwrap();
        let path = self.path(id);
        self.state.studio.models.need(std::slice::from_ref(&path));
        self.edit(Edit::ModelLoaded(path, crate::effects::model::load(&file)))
    }

    /// Opens the step with the joints and finds them.
    pub fn place_joints(&mut self, guess: Option<Guess>) {
        self.edit(Edit::Show(Step::Skeleton));
        self.load_figure(5);
        self.edit(Edit::Guessed(self.path(5), guess));
        assert!(self.state.stage_joints().is_some());
    }

    fn joint(&self, joint: Joint) -> [f32; 3] {
        self.state.stage_joints().unwrap().get(joint)
    }
}

fn guesses(effects: &[Effect]) -> Vec<PathBuf> {
    let guess = |effect: &Effect| match effect {
        Effect::GuessJoints(loaded) => Some(loaded.path.clone()),
        _ => None,
    };
    effects.iter().filter_map(guess).collect()
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
}

#[test]
fn a_character_gets_a_skeleton_and_goes_to_a_game_engine() {
    let mut ui = knight_after(5);
    assert_eq!((step(&ui), ui.state.studio.rigged), (Step::Prepare, None));
    assert!(ui.shows("Optional, for characters"));
    let mut effects = ui.click("Next: Skeleton");
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Skeleton, Some(5)));
    assert_eq!(ui.state.studio.camera, Camera::default().looking_from(Side::Front));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Joints));
    assert!(ui.next().is_empty());
    effects.extend(ui.load_figure(5));
    assert_eq!(guesses(&effects), [ui.path(5)]);
    assert!(ui.shows("Looking for the joints"));
    assert!(guesses(&ui.edit(Edit::Fit)).is_empty(), "it is looked for once");
    ui.edit(Edit::Guessed(ui.path(5), Some(sure())));
    assert!(!ui.shows(UNUSUAL) && !ui.shows("Looking for the joints"));

    ui.click("Stiff");
    let id = ui.make();
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    assert_eq!(
        spec,
        JobSpec { written_prompt: spec.written_prompt.clone(), ..rigged("models/5.glb") }
    );
    assert_eq!((ui.state.studio.shown, ui.state.studio.rigged), (Some(id), Some(id)));
    assert_eq!(ui.state.studio_skeleton_next(), ModelNext::Continue);
    ui.click("Next: Export");
    assert_eq!(step(&ui), Step::Export);
    assert!(ui.shows("Has a skeleton") && ui.shows("One GLB with the skeleton"));

    ui.send(Message::Export(export::Message::Folder("/home/me/game".into())));
    let exported = |ui: &mut Ui| match commands(ui.next())[..] {
        [Command::Export { job, profile: ExportProfile::Godot, .. }] => job,
        ref other => panic!("{other:?}"),
    };
    assert_eq!(exported(&mut ui), id);
    ui.click("Without");
    assert!(ui.shows("One GLB. Godot"), "a character has no collision");
    assert_eq!(exported(&mut ui), 5);
}

#[test]
fn a_character_takes_the_chosen_movements_along() {
    let mut ui = knight_after(6);
    ui.load_figure(6);
    let chosen = |ui: &Ui| -> Vec<String> {
        ui.state.exports.movements().iter().map(|movement| movement.id.clone()).collect()
    };
    assert_eq!(chosen(&ui), USUAL);
    // What plays can be added and taken out, in every step.
    ui.click("Fighting");
    ui.click("Punch: left hand");
    let punch = Movement::find("punch").unwrap();
    ui.send(Message::Export(export::Message::Movement(punch, true)));
    assert_eq!(chosen(&ui), ["idle", "walk", "run", "punch"]);
    ui.click("Next: Export");
    assert!(ui.shows("4 of 54") && ui.shows("One GLB with the skeleton and the movements"));
    ui.click("Run");
    assert_eq!(chosen(&ui), ["idle", "walk", "punch"]);

    ui.send(Message::Export(export::Message::Folder("/home/me/game".into())));
    let sent = |ui: &mut Ui| {
        let sent = commands(ui.next());
        let [Command::Export { job, profile, movements, .. }] = &sent[..] else {
            panic!("{sent:?}")
        };
        let result = Export::Failed("It was stopped.".into());
        ui.event(Event::Exported { job: *job, profile: *profile, result });
        movements.clone()
    };
    assert_eq!(sent(&mut ui), ["idle", "walk", "punch"]);
    ui.click("None");
    assert!(ui.shows("0 of 54") && ui.shows("One GLB with the skeleton. Godot"));
    assert!(sent(&mut ui).is_empty());
    ui.click("All");
    assert_eq!(sent(&mut ui).len(), Movement::all().len());
    // Without the skeleton there is nothing that could move.
    ui.click("Without");
    assert!(!ui.shows("54 of 54"));
    assert!(sent(&mut ui).is_empty());

    // The choice comes back from the settings. What does not exist any more is left out.
    let mut start = snapshot(EngineState::Ready, Vec::new(), knight(), Vec::new());
    start.settings.export_movements = vec!["dance".into(), "fly".into()];
    ui.event(Event::Snapshot(Box::new(start)));
    assert_eq!(chosen(&ui), ["dance"]);
}

#[test]
fn other_objects_go_on_without_a_skeleton() {
    let mut ui = super::studio::studio_after(5);
    ui.click("Next: Export");
    assert_eq!(step(&ui), Step::Export);
    assert!(!ui.shows("With skeleton") && ui.shows("One GLB with collision"));
    ui.click("Skeleton");
    assert_eq!(step(&ui), Step::Skeleton);

    let ui = knight_after(4);
    assert!(!ui.state.studio_reached(Step::Skeleton) && ui.shows("Needs step 4"));
}

#[test]
fn joints_that_are_only_roughly_in_place_are_pointed_out() {
    let mut ui = knight_after(5);
    ui.place_joints(Some(Guess { sure: false, ..sure() }));
    assert!(ui.shows(UNUSUAL));

    ui.edit(Edit::New);
    ui.edit(Edit::Open(5));
    ui.place_joints(Some(sure()));
    assert!(!ui.shows(UNUSUAL) && ui.shows("Check wrists, elbows and toes"));
}

#[test]
fn a_model_without_volume_cannot_get_a_skeleton() {
    let mut ui = knight_after(5);
    ui.edit(Edit::Show(Step::Skeleton));
    ui.load_figure(5);
    let effects = ui.edit(Edit::Guessed(ui.path(5), None));
    assert!(guesses(&effects).is_empty(), "it is not looked for again");
    assert!(ui.shows("This model has no volume, so it cannot get a skeleton."));
    assert!(!ui.shows("Looking for the joints"));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Flat));
    assert!(ui.next().is_empty());
    // It can be exported as it is.
    ui.click("Export");
    assert_eq!((step(&ui), ui.state.exportable()), (Step::Export, Some(5)));
}

#[test]
fn a_late_answer_for_another_model_is_ignored() {
    let mut ui = knight_after(5);
    ui.edit(Edit::Show(Step::Skeleton));
    ui.load_figure(5);
    // In the meantime there is a larger version.
    let mut form = Prepare::usual(prepare::Kind::Character, TITLE);
    form.update(prepare::Message::Size("2.2".into()));
    let mut spec = ui.state.jobs.get(5).unwrap().spec.clone();
    spec.params = form.params("models/4.glb").unwrap();
    ui.event(Event::Job(asset_job(7, JobStatus::Running, spec)));
    ui.finish(7);
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Skeleton, Some(7)));
    ui.edit(Edit::Guessed(ui.path(5), Some(sure())));
    assert!(ui.state.stage_joints().is_none());
    let effects = ui.load_figure(7);
    assert_eq!(guesses(&effects), [ui.path(7)]);
    ui.edit(Edit::Guessed(ui.path(7), Some(sure())));
    assert!(ui.state.stage_joints().is_some());
}

#[test]
fn both_sides_move_alike_until_that_is_switched_off() {
    let mut ui = knight_after(5);
    ui.place_joints(Some(sure()));
    ui.drag(Joint::LeftKnee, [0.2, 0.6, 0.1]);
    assert!(close(ui.joint(Joint::RightKnee), [-0.2, 0.6, 0.1]));
    ui.drag(Joint::Chest, [0.3, 1.3, 0.0]);
    assert!(close(ui.joint(Joint::Chest), [0.0, 1.3, 0.0]), "it stays in the middle");
    assert!(ui.shows("Chest") && ui.shows("as high as the armpits"));

    ui.change(Change::Both(false));
    ui.drag(Joint::RightKnee, [-0.3, 0.7, 0.0]);
    ui.drag(Joint::Hips, [0.05, 1.0, 0.0]);
    assert!(close(ui.joint(Joint::LeftKnee), [0.2, 0.6, 0.1]));
    // The middle is where it was at the start.
    ui.change(Change::Both(true));
    ui.drag(Joint::RightKnee, [-0.3, 0.7, 0.0]);
    assert!(close(ui.joint(Joint::LeftKnee), [0.3, 0.7, 0.0]));
    // Who works on both sides alike does so with the next character too.
    ui.change(Change::Both(false));
    ui.edit(Edit::New);
    assert!(!ui.state.studio.skeleton.both);
}

#[test]
fn moves_can_be_taken_back() {
    let undo = |ui: &mut Ui| {
        let key = keyboard::Key::Character("z".into());
        ui.send(shortcut(&key, Modifiers::CTRL, event::Status::Ignored).unwrap());
    };
    let mut ui = knight_after(5);
    ui.place_joints(Some(sure()));
    assert!(ui.click("Find the joints again").is_empty() && !ui.state.studio.skeleton.can_undo());
    let start = ui.joint(Joint::LeftElbow);
    ui.drag(Joint::LeftElbow, [0.4, 1.3, 0.0]);
    ui.drag(Joint::LeftElbow, [0.4, 1.2, 0.0]);
    ui.click("Find the joints again");
    assert_eq!(ui.joint(Joint::LeftElbow), start);
    undo(&mut ui);
    assert!(close(ui.joint(Joint::LeftElbow), [0.4, 1.2, 0.0]));
    ui.click("Undo");
    assert!(close(ui.joint(Joint::LeftElbow), [0.4, 1.3, 0.0]));
    undo(&mut ui);
    undo(&mut ui);
    assert_eq!(ui.joint(Joint::LeftElbow), start);
}

#[test]
fn a_finished_character_can_be_tried_and_changed() {
    let mut ui = knight_after(6);
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Skeleton, Some(6)));
    assert_eq!(ui.state.studio.skeleton.bend, Bend::Stiff);
    ui.load_figure(6);
    assert_eq!(ui.state.stage_act(), Some(Act::default()));
    let camera = ui.state.studio.camera;
    ui.click("Squat");
    assert_eq!(ui.state.posed_view().act, Pose::Squat.into());
    assert_eq!(ui.state.studio.camera, camera.fitted_for_poses(), "room for raised arms");
    ui.edit(Edit::Camera(camera.zoomed(3.0)));
    ui.click("Arms up");
    assert_eq!(ui.state.studio.camera, camera.zoomed(3.0), "the user has chosen this view");
    ui.edit(Edit::Fit);
    assert_eq!(ui.state.studio.camera, camera.fitted_for_poses());
    ui.click("As made");
    ui.edit(Edit::Fit);
    assert_eq!(ui.state.studio.camera, camera.fitted());
    assert!(!ui.state.needs_frames());
    ui.click("Walking");
    assert!(ui.state.stage_act().unwrap().is_rest(), "looking at the list plays nothing");
    ui.click("Walk");
    assert_eq!(ui.state.posed_view().act, Movement::find("walk").unwrap().into());
    assert_eq!(ui.state.studio.camera, camera.fitted_for_poses(), "room for the movement");
    assert!(ui.state.needs_frames());
    let start = Instant::now();
    ui.edit(Edit::Frame(start));
    ui.edit(Edit::Frame(start + Duration::from_millis(1500)));
    assert_eq!(ui.state.posed_view().time, 1.5);
    ui.send(Message::Go(Page::Library));
    assert!(!ui.state.needs_frames());
    ui.send(Message::Go(Page::Studio));

    // Other models are shown as they were made.
    ui.edit(Edit::Open(5));
    assert!(!ui.state.needs_frames() && ui.state.stage_act().is_none());
    assert!(ui.state.posed_view().act.is_rest());
    assert!(ui.state.stage_joints().is_some(), "the joints of the job");
    assert!(ui.shows("Show this version"));
    ui.next();
    assert_eq!(ui.state.studio.shown, Some(6));

    ui.click("Move the joints");
    assert_eq!((ui.state.studio.shown, step(&ui)), (Some(5), Step::Skeleton));
    ui.drag(Joint::LeftElbow, [0.4, 1.4, 0.0]);
    assert_eq!(ui.state.studio_skeleton_next(), ModelNext::Make);
    let second = ui.make();
    assert_eq!(ui.state.studio.shown, Some(second));
    assert_eq!(ui.state.stage_act(), Some(Act::default()));
    // The first version is found again with its joints.
    ui.click("Move the joints");
    ui.change(Change::Undo);
    assert_eq!(ui.state.studio_skeleton_next(), ModelNext::Show(6));

    // The movements can be tried in other steps too.
    ui.edit(Edit::Open(second));
    ui.edit(Edit::Show(Step::Export));
    assert!(ui.shows("Walk"));
    ui.click("Skeleton");
    ui.click("Move the joints");
    assert_eq!((ui.state.studio.shown, step(&ui)), (Some(5), Step::Skeleton));
}

#[test]
fn joints_that_move_in_the_meantime_stay_on_the_stage() {
    let mut ui = knight_after(5);
    ui.place_joints(Some(sure()));
    let effects = ui.next();
    let id = ui.accept(effects)[0];
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Working));
    ui.drag(Joint::LeftElbow, [0.4, 1.4, 0.0]);
    ui.finish(id);
    assert_eq!((ui.state.studio.shown, ui.state.studio.rigged), (Some(5), Some(id)));
    assert!(close(ui.joint(Joint::LeftElbow), [0.4, 1.4, 0.0]));
    assert!(ui.shows("The skeleton of \"Knight in worn plate armour\" is finished."));

    // On another page, the message is all there is to see.
    let mut ui = knight_after(5);
    ui.place_joints(Some(sure()));
    let effects = ui.next();
    let id = ui.accept(effects)[0];
    ui.send(Message::Go(Page::Create));
    ui.finish(id);
    assert!(ui.shows("The skeleton of"));
    ui.send(Message::Go(Page::Studio));
    assert_eq!(ui.state.studio.shown, Some(id));
}

#[test]
fn a_failed_skeleton_can_be_repeated_or_cancelled() {
    let mut ui = knight_after(5);
    ui.place_joints(Some(sure()));
    let effects = ui.next();
    let id = ui.accept(effects)[0];
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    ui.event(Event::Job(job(id, JobStatus::Running, spec.clone())));
    assert_eq!(commands(ui.click("Cancel")), [Command::Cancel(id)]);
    ui.event(Event::Job(failed(id, ErrorKind::Other, spec)));
    assert!(ui.shows("The skeleton could not be made"));
    let retry = Command::Retry { job: id, low_memory: false };
    assert_eq!(commands(ui.click("Try again")), [retry]);
    ui.click("Back");
    assert!(ui.state.studio_failure().is_none() && ui.state.stage_joints().is_some());
    assert_eq!(ui.state.studio_blocked(), None);

    ui.event(Event::Tools(false));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::Tools));
}

#[test]
fn a_character_opens_with_all_that_led_to_it() {
    let mut ui = knight_after(6);
    ui.edit(Edit::New);
    ui.send(Message::Go(Page::Library));
    ui.send(Message::Library(library::Message::Show(Show::Models)));
    assert_eq!(ui.state.library.shown, [6, 5, 4, 3]);
    ui.send(Message::Library(library::Message::Click(6)));
    assert!(ui.shows("3D character with a skeleton") && ui.shows("Show it without its skeleton"));
    ui.click("Open in 3D");
    let studio = &ui.state.studio;
    assert_eq!((studio.model, studio.ready, studio.rigged), (Some(4), Some(5), Some(6)));
    assert_eq!((studio.shown, studio.kind), (Some(6), prepare::Kind::Character));
    assert_eq!(studio.picture.as_ref().unwrap().path, "images/1.png");
    assert_eq!(step(&ui), Step::Skeleton);
    // Its tile says what it is.
    assert!(ui.shows("Character"));

    // Of a job from the future or a damaged one, the joints are looked for again.
    let mut jobs = knight();
    jobs[0].spec.params.insert("joints".into(), ParamValue::Text("hips 0 0".into()));
    let mut ui = super::studio::studio(jobs);
    assert_eq!(ui.state.studio.shown, Some(6));
    ui.click("Move the joints");
    assert_eq!(guesses(&ui.load_figure(5)), [ui.path(5)]);
}

#[test]
fn work_on_a_skeleton_continues_after_a_restart() {
    let mut jobs = knight();
    (jobs[0].status, jobs[0].outputs) = (JobStatus::Running, Vec::new());
    let mut ui = studio(jobs);
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Skeleton, Some(5)));
    assert_eq!(ui.state.studio_progress().unwrap().id, 6);
    assert_eq!(ui.state.stage_joints().map(Joints::to_text), Some(joints().to_text()));
    ui.finish(6);
    assert_eq!(ui.state.studio.shown, Some(6));
}

#[test]
fn deleting_a_character_leads_back_to_its_joints() {
    let mut ui = knight_after(6);
    let effects = ui.event(Event::JobRemoved(6));
    assert!(effects.iter().any(|effect| {
        matches!(effect, Effect::DeleteCover(file) if file.ends_with("covers/6-6.png"))
    }));
    assert_eq!((ui.state.studio.shown, ui.state.studio.rigged), (Some(5), None));
    assert_eq!((step(&ui), ui.state.stage_joints().is_some()), (Step::Skeleton, true));

    // Without the model it was made from, a character can still be tried and exported.
    let mut ui = knight_after(6);
    ui.send(Message::Act(On { action: Action::Delete, job: 5 }));
    assert_eq!(ui.state.dialog, Some(Dialog::DeleteResults(vec![5])));
    assert!(ui.shows("Something else was made from it"));
    ui.send(Message::CloseDialog);
    ui.event(Event::JobRemoved(5));
    let check = |ui: &mut Ui| {
        assert_eq!((ui.state.studio.shown, ui.state.studio.ready), (Some(6), None));
        assert_eq!((step(ui), ui.state.studio_blocked()), (Step::Skeleton, None));
        assert!(!ui.shows("Move the joints"));
        ui.click("Next: Export");
        assert_eq!(ui.state.exportable(), Some(6));
        assert!(!ui.shows("With skeleton"));
    };
    check(&mut ui);
    let mut ui = studio(knight().into_iter().filter(|job| job.id != 5).collect());
    check(&mut ui);
}

#[test]
fn damaged_files_of_characters_are_explained() {
    let mut ui = knight_after(6);
    let reason = "The file of this 3D model is damaged. Make it again.";
    ui.edit(Edit::ModelLoaded(ui.path(6), Err(reason.into())));
    assert!(ui.shows(reason));
    assert_eq!(ui.state.studio_skeleton_next(), ModelNext::Make);
    assert_eq!(enqueued(ui.next()).len(), 1);

    let mut ui = knight_after(5);
    ui.edit(Edit::Show(Step::Skeleton));
    ui.edit(Edit::ModelLoaded(ui.path(5), Err(reason.into())));
    assert_eq!(ui.state.studio_blocked(), Some(Blocked::ReadyDamaged));
    assert!(ui.shows("Do step 4 again"));
}

#[test]
fn placed_joints_survive_other_triangles_but_not_another_size() {
    let prepare = |ui: &mut Ui, change| {
        ui.edit(Edit::Show(Step::Prepare));
        ui.edit(Edit::Prepare(change));
        let id = ui.make();
        assert_eq!((ui.state.studio.ready, ui.state.studio.rigged), (Some(id), None));
        ui.edit(Edit::Show(Step::Skeleton));
        id
    };
    let mut ui = knight_after(6);
    ui.load_figure(6);
    ui.click("Move the joints");
    ui.load_figure(5);
    ui.drag(Joint::LeftElbow, [0.4, 1.4, 0.0]);
    let id = prepare(&mut ui, prepare::Message::Triangles("20000".into()));
    assert!(guesses(&ui.load_figure(id)).is_empty());
    assert!(close(ui.joint(Joint::LeftElbow), [0.4, 1.4, 0.0]));
    assert!(!matches!(ui.state.studio_blocked(), Some(Blocked::Joints)));
    let id = prepare(&mut ui, prepare::Message::Size("1.5".into()));
    assert!(ui.state.stage_joints().is_none());
    assert_eq!(guesses(&ui.load_figure(id)), [ui.path(id)]);
}

#[test]
fn characters_survive_the_pictures_they_came_from() {
    let mut ui = knight_after(6);
    ui.event(Event::JobRemoved(1));
    ui.event(Event::JobRemoved(2));
    assert_eq!(ui.state.studio.cut_out.as_ref().unwrap().look, Look::Missing);
    assert_eq!((step(&ui), ui.state.studio.shown), (Step::Skeleton, Some(6)));
}

#[test]
fn settings_of_a_character_are_read_back() {
    let read = Skeleton::from_job(&knight()[0]);
    let spec = rigged("models/5.glb");
    let name = "knight_in_worn_plate_armour";
    assert_eq!(read.params("models/5.glb", name), Some(spec.params));
    assert_eq!(read.params("models/9.glb", name), None, "joints belong to one model");
}

#[test]
fn everything_in_the_step_can_be_reached_with_the_keyboard() {
    let mut ui = knight_after(6);
    ui.load_figure(6);
    let sent = super::focus::reached(&ui, keyboard::key::Named::Enter);
    let has = |sent: &[Message], wanted: &dyn Fn(&Edit) -> bool| {
        sent.iter().any(|message| matches!(message, Message::Studio(edit) if wanted(edit)))
    };
    for pose in Pose::ALL {
        assert!(
            has(&sent, &|edit| matches!(edit, Edit::Act(it) if *it == pose.into())),
            "{pose:?}"
        );
    }
    for (kind, _) in Movement::groups() {
        assert!(has(&sent, &|edit| matches!(edit, Edit::Acts(Some(it)) if *it == kind)), "{kind}");
    }
    // The longest list, a part of which has to be scrolled to in a small window.
    let (kind, movements) = Movement::groups().max_by_key(|(_, all)| all.len()).unwrap();
    let act = Act::from(&movements[0]);
    ui.edit(Edit::Acts(Some(kind)));
    ui.edit(Edit::Act(act));
    let sent = super::focus::reached(&ui, keyboard::key::Named::Enter);
    for movement in movements {
        let plays = |edit: &Edit| matches!(edit, Edit::Act(it) if *it == movement.into());
        assert!(has(&sent, &plays), "{}", movement.id);
    }
    let switch = |message: &Message| matches!(message, Message::Export(export::Message::Movement(it, true)) if act == (*it).into());
    assert!(sent.iter().any(switch));
    assert!(has(&sent, &|edit| matches!(edit, Edit::MoveJoints)));
    ui.edit(Edit::MoveJoints);
    let sent = super::focus::reached(&ui, keyboard::key::Named::Enter);
    assert!(has(&sent, &|edit| matches!(edit, Edit::Skeleton(Change::Both(false)))));
    assert!(has(&sent, &|edit| matches!(edit, Edit::Skeleton(Change::Bend(Bend::Soft)))));
    assert!(has(&sent, &|edit| matches!(edit, Edit::From3d(Side::Left))));
}
