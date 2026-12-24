//! Step 5: where the joints of a character are, how it bends, and the poses to try it out.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use lp_core::movement::Act;
use lp_core::rig::{Joint, Joints};
use lp_core::{Job, JobId, ParamValue};
use lp_viewport::{Guess, JointEvent, Model, Shading, Side, View};

use super::Step;
use super::asset::Asset;
use super::prepare::Prepare;
use crate::state::{Effect, Page, State};

/// Moves that can be taken back.
const MOVES: usize = 100;

/// How gradually the surface bends at the joints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Bend {
    Stiff,
    #[default]
    Normal,
    Soft,
}

impl Bend {
    pub const ALL: [Self; 3] = [Self::Stiff, Self::Normal, Self::Soft];

    fn softness(self) -> f64 {
        match self {
            Self::Stiff => 0.15,
            Self::Normal => 0.5,
            Self::Soft => 0.85,
        }
    }

    pub fn of(job: &Job) -> Self {
        let softness = Asset::of(job).and_then(|asset| asset.number("softness"));
        let Some(softness) = softness else { return Self::default() };
        let far = |bend: &Self| (bend.softness() - softness).abs();
        Self::ALL.into_iter().min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Joint(JointEvent),
    /// Whether one side follows the other.
    Both(bool),
    Bend(Bend),
    /// Throws away what the user has moved.
    FindAgain,
    Undo,
}

#[derive(Debug, Clone)]
pub struct Skeleton {
    /// The model that the joints belong to, relative to the library.
    of: Option<String>,
    joints: Option<Joints>,
    /// Where they were found. Not known for those that come from a job.
    found: Option<Joints>,
    /// Off if every joint has to be checked.
    pub sure: bool,
    /// The plane between the left and the right side.
    middle: f32,
    pub both: bool,
    pub bend: Bend,
    pub chosen: Option<Joint>,
    /// The joints before each move, the last one at the end.
    before: Vec<Joints>,
    /// The joint that is being moved.
    moving: Option<Joint>,
    /// A model without volume. No joints were found in it.
    flat: Option<String>,
}

impl Default for Skeleton {
    fn default() -> Self {
        Self {
            of: None,
            joints: None,
            found: None,
            sure: true,
            middle: 0.0,
            both: true,
            bend: Bend::default(),
            chosen: None,
            before: Vec::new(),
            moving: None,
            flat: None,
        }
    }
}

impl Skeleton {
    pub fn update(&mut self, message: Message) {
        match message {
            Message::Joint(JointEvent::Choose(joint)) => {
                (self.chosen, self.moving) = (joint, None);
            }
            Message::Joint(JointEvent::Place(joint, place)) => self.place(joint, place),
            Message::Both(both) => self.both = both,
            Message::Bend(bend) => self.bend = bend,
            Message::FindAgain => {
                self.remember();
                self.joints = self.found;
            }
            Message::Undo => {
                if let Some(joints) = self.before.pop() {
                    (self.joints, self.moving) = (Some(joints), None);
                }
            }
        }
    }

    /// Everything between pressing and releasing the button is one move.
    fn place(&mut self, joint: Joint, place: [f32; 3]) {
        if self.moving != Some(joint) {
            self.remember();
            (self.chosen, self.moving) = (Some(joint), Some(joint));
        }
        let Some(joints) = &mut self.joints else { return };
        if self.both {
            joints.set_both(joint, place, self.middle);
        } else {
            joints.set(joint, place);
        }
    }

    fn remember(&mut self) {
        self.before.extend(self.joints);
        let old = self.before.len().saturating_sub(MOVES);
        self.before.drain(..old);
        self.moving = None;
    }

    /// `None` if they were not found yet.
    pub fn joints_of(&self, model: &str) -> Option<&Joints> {
        self.joints.as_ref().filter(|_| self.belongs_to(model))
    }

    fn belongs_to(&self, model: &str) -> bool {
        self.of.as_deref() == Some(model)
    }

    /// Whether looking for the joints again could change something.
    pub fn is_changed(&self) -> bool {
        self.joints.is_some() && self.joints != self.found
    }

    pub fn can_undo(&self) -> bool {
        !self.before.is_empty()
    }

    pub fn found(&mut self, model: String, guess: Guess) {
        if !self.belongs_to(&model) {
            self.before.clear();
            self.chosen = None;
        }
        (self.of, self.sure) = (Some(model), guess.sure);
        self.middle = guess.joints.get(Joint::Hips)[0];
        (self.joints, self.found, self.moving) = (Some(guess.joints), Some(guess.joints), None);
    }

    /// `None` as long as the joints are missing.
    pub fn params(&self, model: &str, name: &str) -> Option<BTreeMap<String, ParamValue>> {
        let joints = self.joints_of(model)?;
        let params = [
            ("model", ParamValue::Text(model.into())),
            ("name", ParamValue::Text(name.into())),
            ("joints", ParamValue::Text(joints.to_text())),
            ("softness", ParamValue::Float(self.bend.softness())),
        ];
        Some(params.into_iter().map(|(name, value)| (name.to_owned(), value)).collect())
    }

    /// Keeps how the user likes to work.
    pub fn like(self, old: &Self) -> Self {
        Self { both: old.both, ..self }
    }

    /// The settings that `job` was made with.
    pub fn from_job(job: &Job) -> Self {
        let asset = Asset::of(job);
        let joints = asset.and_then(|asset| Joints::from_text(asset.text("joints")?));
        Self {
            of: asset.map(|asset| asset.input().to_owned()),
            joints,
            middle: joints.map_or(0.0, |joints| joints.get(Joint::Hips)[0]),
            bend: Bend::of(job),
            ..Self::default()
        }
    }
}

/// A loaded model and the file it came from, which tells it apart from others.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub path: PathBuf,
    pub model: Model,
}

impl PartialEq for Loaded {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

/// What the character on the stage does.
#[derive(Debug, Clone, Copy)]
pub struct Posed {
    job: JobId,
    act: Act,
    since: Option<Instant>,
    /// Seconds.
    time: f32,
}

impl State {
    /// Whether the stage shows the joints, and not the finished character or something else.
    pub fn places_joints(&self) -> bool {
        let studio = &self.studio;
        studio.step == Step::Skeleton && studio.ready.is_some() && studio.shown == studio.ready
    }

    /// The joints on the stage, once they were found.
    pub fn stage_joints(&self) -> Option<&Joints> {
        let file = self.model_file(self.studio.ready).filter(|_| self.places_joints())?;
        self.studio.skeleton.joints_of(&file)
    }

    /// Whether the prepared model has no volume, so that it cannot get a skeleton.
    pub fn is_flat(&self) -> bool {
        let file = self.model_file(self.studio.ready);
        file.is_some_and(|file| self.studio.skeleton.flat == Some(file))
    }

    pub(super) fn update_skeleton(&mut self, message: Message) {
        let shows_joints = self.stage_joints().is_some();
        let may = match message {
            Message::Joint(_) | Message::FindAgain => shows_joints,
            Message::Undo => self.places_joints(),
            Message::Both(_) | Message::Bend(_) => true,
        };
        if may {
            self.studio.skeleton.update(message);
        }
    }

    /// Starts with the finished character, or else with the joints.
    pub(super) fn enter_skeleton(&mut self) {
        self.adopt_joints();
        if self.studio.rigged.is_some() {
            self.studio.shown = self.studio.rigged;
            return;
        }
        self.move_joints();
        if self.stage_joints().is_none() {
            self.studio.camera = self.studio.camera.looking_from(Side::Front).fitted();
        }
    }

    pub(super) fn move_joints(&mut self) {
        if self.studio.ready.is_none() {
            return;
        }
        self.studio.shown = self.studio.ready;
        // There are no joints on a flat texture.
        if self.studio.view.shading == Shading::Uv {
            self.studio.view.shading = Shading::Lit;
        }
    }

    /// The same model with other triangles or another name keeps the joints that were placed.
    fn adopt_joints(&mut self) {
        let Some(file) = self.model_file(self.studio.ready) else { return };
        let Some(old) = self.studio.skeleton.of.clone().filter(|old| *old != file) else { return };
        let maker = |file: &str| self.jobs.maker(file.as_ref());
        if let (Some(old), Some(new)) = (maker(&old), maker(&file))
            && Asset::of(old).map(|asset| asset.input()) == Asset::of(new).map(|a| a.input())
            && Prepare::from_job(old).stands_like(&Prepare::from_job(new))
        {
            self.studio.skeleton.of = Some(file);
        }
    }

    /// Looks for the joints of the prepared model as soon as it is loaded.
    pub(in crate::state) fn guess_joints(&mut self) -> Option<Effect> {
        if self.page != Page::Studio || !self.places_joints() {
            return None;
        }
        self.adopt_joints();
        if self.stage_joints().is_some() || self.is_flat() {
            return None;
        }
        let path = self.stage_path().filter(|path| self.studio.guessing.as_ref() != Some(path))?;
        let model = self.studio.models.ready(&path)?.clone();
        self.studio.guessing = Some(path.clone());
        Some(Effect::GuessJoints(Loaded { path, model }))
    }

    pub(super) fn joints_guessed(&mut self, path: &PathBuf, guess: Option<Guess>) {
        if self.studio.guessing.as_ref() == Some(path) {
            self.studio.guessing = None;
        }
        let Some(file) = self.model_file(self.studio.ready) else { return };
        // The user may have gone on to another model, or have taken back the search.
        if self.absolute(&file) != *path || self.studio.skeleton.joints_of(&file).is_some() {
            return;
        }
        match guess {
            Some(guess) => self.studio.skeleton.found(file, guess),
            None => self.studio.skeleton.flat = Some(file),
        }
    }

    // --- Poses and movements ---

    /// What the character on the stage does. `None` if something else is there.
    pub fn stage_act(&self) -> Option<Act> {
        let job = self.studio.shown.filter(|_| self.shows_character())?;
        let posed = self.studio.posed.filter(|posed| posed.job == job);
        Some(posed.map(|posed| posed.act).unwrap_or_default())
    }

    fn shows_character(&self) -> bool {
        let job = self.studio.shown.and_then(|id| self.jobs.get(id));
        job.and_then(Asset::of).is_some_and(|asset| asset.is_rigged())
    }

    pub(super) fn play(&mut self, act: Act) {
        if let Some(job) = self.studio.shown.filter(|_| self.shows_character()) {
            self.studio.posed = Some(Posed { job, act, since: None, time: 0.0 });
            // A view that the user has chosen stays.
            if self.studio.camera == self.studio.camera.fitted() {
                self.fit_model();
            }
        }
    }

    /// Shows the whole model, with raised arms if it is in a pose.
    pub(super) fn fit_model(&mut self) {
        let posed = self.stage_act().is_some_and(|act| !act.is_rest());
        let camera = self.studio.camera;
        self.studio.camera = if posed { camera.fitted_for_poses() } else { camera.fitted() };
    }

    pub(super) fn next_frame(&mut self, now: Instant) {
        if let Some(posed) = &mut self.studio.posed {
            let since = *posed.since.get_or_insert(now);
            posed.time = now.saturating_duration_since(since).as_secs_f32();
        }
    }

    /// How the model on the stage is drawn.
    pub fn posed_view(&self) -> View {
        let act = self.stage_act().unwrap_or_default();
        let time = self.studio.posed.map_or(0.0, |posed| posed.time);
        View { act, time, ..self.studio.view }
    }

    /// Whether something on the stage moves by itself.
    pub fn needs_frames(&self) -> bool {
        self.page == Page::Studio
            && self.studio.step >= Step::Model
            && self.compare.is_none()
            && self.stage_act().is_some_and(Act::moves)
            && self.studio_failure().is_none()
            && self.stage_model().is_some_and(|(_, is_current)| is_current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_drag_is_one_move() {
        let place = |x| Message::Joint(JointEvent::Place(Joint::LeftElbow, [x, 1.0, 0.0]));
        let mut form = Skeleton::default();
        let start = Joints::new(|joint| [0.1 * joint as usize as f32, 1.0, 0.0]);
        form.found("a.glb".into(), Guess { joints: start, sure: true });
        for x in [0.5, 0.6, 0.7] {
            form.update(place(x));
        }
        form.update(Message::Joint(JointEvent::Choose(Some(Joint::LeftElbow))));
        form.update(place(0.4));
        let elbow = |form: &Skeleton| form.joints_of("a.glb").unwrap().get(Joint::LeftElbow)[0];
        assert_eq!(elbow(&form), 0.4);
        form.update(Message::Undo);
        assert_eq!(elbow(&form), 0.7);
        form.update(Message::Undo);
        assert!(!form.can_undo() && !form.is_changed());
        form.update(Message::Undo);
        assert_eq!(form.joints_of("a.glb"), Some(&start));
        for _ in 0..2 * MOVES {
            form.update(Message::Joint(JointEvent::Choose(None)));
            form.update(place(0.1));
        }
        assert_eq!(form.before.len(), MOVES);
    }
}
