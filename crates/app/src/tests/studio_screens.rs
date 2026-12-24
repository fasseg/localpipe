//! Every state of the 3D page for `screens.rs`. The ones with a model need a graphics card:
//! `ICED_TEST_BACKEND=wgpu LOCALPIPE_ONLY=3d LOCALPIPE_SCREENS=/some/folder cargo test ...`

use lp_core::ExportProfile;
use lp_core::api::{Export, Progress};

use super::studio::{GOOD, asset_job, lantern, studio, studio_after};
use super::*;
use crate::demo::{Object, Part};
use crate::state::create::{Measured, Message as Words, Source};
use crate::state::export;
use crate::state::studio::prepare::{self, Prepare};
use crate::state::studio::shape::{self, Quality as Level};
use crate::state::studio::{From, Message as Edit, Seen, Step};
use crate::state::{Menu, Page, library};

fn after(mut ui: Ui, messages: Vec<Edit>) -> Ui {
    messages.into_iter().for_each(|message| drop(ui.edit(message)));
    ui
}

fn running(ui: &mut Ui, id: JobId, stage: &str, step: (u32, u32)) {
    let progress = Progress { job: id, stage: stage.into(), step: Some(step), nodes: step };
    ui.event(Event::Progress(progress));
}

/// Puts an invented model on the stage, if there is a graphics card.
fn drawn(mut ui: Ui) -> Ui {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("model.glb");
    for job in ui.state.jobs.iter().cloned().collect::<Vec<_>>() {
        let Some(path) = ui.state.output(&job).filter(|_| job.id > 2) else { continue };
        let object = Object::new(object_seed(&ui.state, &job));
        let ready = job.spec.workflow == "prepare_model";
        let part = |name: String, segments| Part { name, segments };
        let glb = if ready {
            let form = Prepare::from_job(&job);
            let levels = [70, 50, 35].into_iter().enumerate();
            let levels = levels.map(|(level, count)| part(format!("lantern_LOD{level}"), count));
            let parts: Vec<Part> = levels.chain([part("lantern_COL_00".into(), 8)]).collect();
            object.glb(form.metres().unwrap() as f32, true, false, &parts)
        } else {
            let draft = job.spec.workflow.ends_with("draft");
            object.glb(1.0, false, draft, &[part("model".into(), if draft { 100 } else { 158 })])
        };
        std::fs::write(&file, glb).unwrap();
        let model = crate::effects::model::load(&file);
        ui.state.studio.models.need(&[path.clone()]);
        ui.edit(Edit::ModelLoaded(path, model));
    }
    ui
}

fn pictures(done: usize) -> Ui {
    let mut ui = studio(Vec::new());
    ui.edit(Edit::Words(Words::Example("Old iron lantern with a wooden handle")));
    for (id, spec) in (1..).zip(enqueued(ui.edit(Edit::Next))) {
        let status = match id as usize {
            id if id <= done => JobStatus::Succeeded,
            id if id == done + 1 => JobStatus::Running,
            _ => JobStatus::Queued,
        };
        ui.event(Event::Job(job(id, status, spec)));
    }
    if done < 4 {
        running(&mut ui, done as i64 + 1, "Generate image", (5, 8));
    }
    ui
}

fn imported(seen: Seen) -> Ui {
    let mut ui = studio(vec![job(1, JobStatus::Succeeded, spec("a hill", (1024, 1024), 3))]);
    let source = Source { path: "inputs/ab.png".into(), size: Measured::Pending };
    ui.edit(Edit::Imported(Ok(("old iron lantern".into(), source))));
    ui.edit(Edit::Inspected("inputs/ab.png".into(), Some(seen)));
    ui
}

/// The next job of the lantern is being made.
fn making(last: JobId, stage: &str, step: (u32, u32)) -> Ui {
    let mut ui = studio_after(last);
    let effects = if last == 1 {
        ui.edit(Edit::Pick(1));
        let seen = Seen { transparent: false, ..GOOD };
        ui.edit(Edit::Inspected("images/1.png".into(), Some(seen)))
    } else {
        ui.edit(Edit::Next)
    };
    let spec = enqueued(effects).remove(0);
    ui.event(Event::Job(asset_job(last + 1, JobStatus::Running, spec)));
    running(&mut ui, last + 1, stage, step);
    ui
}

fn preparing() -> Ui {
    let mut ui = studio_after(4);
    ui.edit(Edit::Next);
    let spec = enqueued(ui.edit(Edit::Next)).remove(0);
    ui.event(Event::Job(asset_job(6, JobStatus::Running, spec)));
    ui.event(Event::Job(job(7, JobStatus::Running, super::spec("a fox", (1024, 1024), 1))));
    running(&mut ui, 6, "Make levels of detail", (2, 4));
    running(&mut ui, 7, "Generate image", (3, 8));
    ui
}

fn exporting(result: Option<Export>) -> Ui {
    let mut ui = studio_after(5);
    ui.edit(Edit::Next);
    ui.send(Message::Export(export::Message::Folder("/home/me/games/castle/models".into())));
    ui.send(Message::Export(export::Message::Profile(ExportProfile::Unreal)));
    if let Some(result) = result {
        ui.edit(Edit::Next);
        ui.event(Event::Exported { job: 5, profile: ExportProfile::Unreal, result });
    }
    ui
}

fn library(select: Option<JobId>) -> Ui {
    let mut jobs = lantern();
    jobs.extend((0..4).map(|i| {
        job(-i, JobStatus::Succeeded, spec("Rolling hills at dusk", (1360, 768), 30 + i))
    }));
    let mut ui = studio(jobs);
    ui.send(Message::Go(Page::Library));
    if let Some(id) = select {
        ui.send(Message::Library(library::Message::Click(id)));
    }
    ui
}

pub fn screens() -> Vec<(&'static str, Ui)> {
    let target = std::path::PathBuf::from(
        "/home/me/games/castle/models/old_iron_lantern_with_a_wooden_handle_unreal",
    );
    let files = ["old_iron_lantern.fbx", "colour.png", "normal.png"].map(|f| target.join(f));
    let mut missing_models =
        Ui::ready(vec![job(1, JobStatus::Succeeded, lantern().pop().unwrap().spec)]);
    missing_models.send(Message::Go(Page::Studio));
    missing_models.edit(Edit::Pick(1));
    missing_models
        .edit(Edit::Inspected("images/1.png".into(), Some(Seen { transparent: false, ..GOOD })));
    let mut out_of_memory = studio_after(3);
    out_of_memory.edit(Edit::Shape(shape::Message::Quality(Level::Fine)));
    let spec = enqueued(out_of_memory.edit(Edit::Next)).remove(0);
    out_of_memory.event(Event::Job(failed(4, ErrorKind::OutOfMemory, spec)));
    let mut no_tools = studio_after(4);
    no_tools.edit(Edit::Next);
    no_tools.event(Event::Tools(false));
    let mut damaged = studio_after(4);
    let path = damaged.state.stage_path().unwrap();
    let reason = "The file of this 3D model is damaged. Make it again.";
    damaged.edit(Edit::ModelLoaded(path, Err(reason.into())));
    let mut shading = drawn(studio_after(4));
    shading.send(Message::OpenMenu(Menu::Shading));
    let mut small = imported(Seen { size: (300, 288), transparent: false, ..GOOD });
    small.edit(Edit::Show(Step::Picture));
    let mut queue = drawn(preparing());
    queue.send(Message::ToggleQueue);
    let mut collision = drawn(studio_after(5));
    let view = lp_viewport::View { collision: true, wireframe: true, ..Default::default() };
    collision.edit(Edit::View(view));
    let edge = Seen { cut_off: true, ..GOOD };

    vec![
        ("3d-01-empty", studio(Vec::new())),
        ("3d-01b-full-text", {
            let words = |words| Edit::Words(words);
            let character = Edit::Kind(prepare::Kind::Character);
            let example = words(Words::Example("a woman"));
            after(studio(Vec::new()), vec![character, example, words(Words::ToggleFullText)])
        }),
        ("3d-02-from-picture", after(studio(Vec::new()), vec![Edit::From(From::Picture)])),
        ("3d-03-pictures-working", pictures(1)),
        ("3d-04-pictures-done", pictures(4)),
        ("3d-05-unsuitable", small),
        ("3d-06-cut-out", making(1, "Remove background", (1, 2))),
        ("3d-07-cut-out-good", after(studio_after(2), vec![Edit::Show(Step::CutOut)])),
        ("3d-08-cut-out-edge", imported(edge)),
        ("3d-09-models-missing", missing_models),
        ("3d-10-model-start", studio_after(2)),
        (
            "3d-10-model-pixal",
            after(
                studio_after(2),
                vec![Edit::Shape(shape::Message::Sculptor(shape::Sculptor::Pixal))],
            ),
        ),
        ("3d-11-draft-working", making(2, "Find the rough shape", (4, 12))),
        ("3d-12-draft", drawn(studio_after(3))),
        ("3d-13-full-working", drawn(making(3, "Work out the details", (3, 12)))),
        (
            "3d-14-full",
            after(drawn(studio_after(4)), vec![Edit::Shape(shape::Message::ToggleAdvanced)]),
        ),
        ("3d-15-shading", shading),
        ("3d-16-out-of-memory", out_of_memory),
        ("3d-17-damaged", damaged),
        ("3d-18-opening", studio_after(4)),
        ("3d-19-prepare", after(drawn(studio_after(4)), vec![Edit::Next])),
        (
            "3d-28-grid",
            after(
                drawn(studio_after(4)),
                vec![
                    Edit::Next,
                    Edit::Prepare(prepare::Message::Grid("0.5".into())),
                    Edit::Prepare(prepare::Message::Pivot(prepare::Pivot::Corner)),
                ],
            ),
        ),
        ("3d-20-preparing", drawn(preparing())),
        ("3d-21-two-jobs", queue),
        ("3d-22-ready", drawn(studio_after(5))),
        ("3d-23-collision", collision),
        ("3d-24-no-tools", drawn(no_tools)),
        ("3d-25-export", drawn(exporting(None))),
        (
            "3d-26-exported",
            drawn(exporting(Some(Export::Done { folder: target.clone(), files: files.into() }))),
        ),
        ("3d-27-export-exists", drawn(exporting(Some(Export::Exists(target))))),
        ("3d-30-library", library(None)),
        ("3d-31-library-model", library(Some(4))),
        ("3d-32-library-ready", library(Some(5))),
        ("3d-33-library-cut-out", library(Some(2))),
    ]
}
