//! The step with the skeleton for `screens.rs`. See `studio_screens.rs`.

use std::time::{Duration, Instant};

use lp_core::Movement;
use lp_core::api::Progress;
use lp_core::rig::{Joint, Pose};
use lp_viewport::{Guess, JointEvent, Side};

use super::skeleton::{joints, knight_after};
use super::studio::asset_job;
use super::*;
use crate::state::export;
use crate::state::studio::skeleton::Message as Change;
use crate::state::studio::{Message as Edit, Step};
use crate::state::{Page, library};

fn placing(sure: bool) -> Ui {
    let mut ui = knight_after(5);
    ui.place_joints(Some(Guess { joints: joints(), sure }));
    ui
}

fn finished() -> Ui {
    let mut ui = knight_after(6);
    for id in [5, 6] {
        ui.load_figure(id);
    }
    ui
}

fn posing(pose: Pose) -> Ui {
    let mut ui = finished();
    ui.edit(Edit::Act(pose.into()));
    ui
}

fn moving(id: &str) -> Ui {
    let mut ui = finished();
    let movement = Movement::find(id).unwrap();
    ui.edit(Edit::Acts(Some(&movement.group)));
    ui.edit(Edit::Act(movement.into()));
    let start = Instant::now();
    ui.edit(Edit::Frame(start));
    ui.edit(Edit::Frame(start + Duration::from_millis(400)));
    ui
}

pub fn screens() -> Vec<(&'static str, Ui)> {
    let mut next = knight_after(5);
    next.load_figure(5);
    let mut looking = knight_after(5);
    looking.edit(Edit::Show(Step::Skeleton));
    looking.load_figure(5);
    let mut moved = placing(false);
    let elbow = Joint::LeftElbow;
    moved.edit(Edit::Skeleton(Change::Joint(JointEvent::Place(elbow, [0.5, 1.4, 0.0]))));
    let mut from_side = placing(true);
    from_side.edit(Edit::From3d(Side::Left));
    let mut flat = knight_after(5);
    flat.edit(Edit::Show(Step::Skeleton));
    flat.load_figure(5);
    let file = flat.state.absolute("models/5.glb");
    flat.edit(Edit::Guessed(file, None));
    let mut making = placing(true);
    let spec = enqueued(making.edit(Edit::Next)).remove(0);
    making.event(Event::Job(asset_job(6, JobStatus::Running, spec.clone())));
    let (step, nodes) = (Some((2, 3)), (1, 3));
    let stage = "Connect the surface".into();
    making.event(Event::Progress(Progress { job: 6, stage, step, nodes }));
    let mut broken = placing(true);
    let spec = enqueued(broken.edit(Edit::Next)).remove(0);
    broken.event(Event::Job(failed(6, ErrorKind::Other, spec)));
    let mut export = finished();
    export.edit(Edit::Next);
    export.send(Message::Export(export::Message::Folder("/home/me/games/castle".into())));
    let mut still = finished();
    still.edit(Edit::Next);
    still.send(Message::Export(export::Message::Movements(false)));
    let mut library = finished();
    library.send(Message::Go(Page::Library));
    library.send(Message::Library(library::Message::Click(6)));
    vec![
        ("3d-40-character-ready", next),
        ("3d-41-looking-for-joints", looking),
        ("3d-42-joints", placing(true)),
        ("3d-43-joints-unsure-moved", moved),
        ("3d-44-joints-side", from_side),
        ("3d-45-making-skeleton", making),
        ("3d-46-skeleton-failed", broken),
        ("3d-47-character", finished()),
        ("3d-48-pose", posing(Pose::Squat)),
        ("3d-49-character-export", export),
        ("3d-4c-movement", moving("run")),
        ("3d-4d-movement-not-exported", moving("punch")),
        ("3d-4e-character-without-movements", still),
        ("3d-4a-library-character", library),
        ("3d-4b-no-volume", flat),
    ]
}
