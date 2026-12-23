//! Every state of the Materials page for `screens.rs`, with real files from the demo. The ones in
//! 3D need a graphics card, see `studio_screens.rs`: `LOCALPIPE_ONLY=mat`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use lp_core::ExportProfile;
use lp_core::api::{Export, Progress};
use lp_core::material::Metal;
use lp_viewport::Body;

use super::materials::{castle, workshop, workshop_after};
use super::*;
use crate::state::create::{Measured, Source};
use crate::state::export;
use crate::state::materials::item::Item;
use crate::state::materials::texture::{self, From, Kind as Surface};
use crate::state::materials::{Detail, Map, Message as Edit, Step, Tab, finish, kit};
use crate::state::{Menu, Page, library};

/// The files of [`castle`], made once.
fn files() -> &'static Vec<(PathBuf, Vec<u8>)> {
    static FILES: OnceLock<Vec<(PathBuf, Vec<u8>)>> = OnceLock::new();
    FILES.get_or_init(|| {
        let folder = tempfile::tempdir().unwrap();
        let mut jobs = castle();
        jobs.sort_unstable_by_key(|job| job.id);
        let mut files = Vec::new();
        for job in &jobs {
            let made = crate::demo::save_item(folder.path(), &Item::of(job).unwrap()).unwrap();
            for (made, file) in made.iter().zip(&job.outputs) {
                let (from, to) = (folder.path().join(made), folder.path().join(file));
                if from != to {
                    std::fs::rename(&from, &to).unwrap();
                }
                files.push((file.clone(), std::fs::read(to).unwrap()));
            }
        }
        files
    })
}

/// Shows the real files from now on.
fn real(mut ui: Ui) -> Ui {
    let folder = tempfile::tempdir().unwrap();
    ui.state.paths = ProjectPaths::new(folder.path());
    let library = ui.state.paths.library();
    for part in ["images", "models"] {
        std::fs::create_dir_all(library.join(part)).unwrap();
    }
    for (file, content) in files() {
        std::fs::write(library.join(file), content).unwrap();
    }
    ui.folder = Some(folder);
    ui.state.materials.solids = Default::default();
    // Starts to load what is on the stage.
    ui.craft(Edit::Fit);
    ui
}

/// The page with the jobs up to `last`, then with these changes.
fn after(last: JobId, messages: Vec<Edit>) -> Ui {
    changed(real(workshop_after(last)), messages)
}

fn changed(mut ui: Ui, messages: Vec<Edit>) -> Ui {
    messages.into_iter().for_each(|message| drop(ui.craft(message)));
    ui
}

/// Presses the main button. The first job runs, the others wait.
fn working(mut ui: Ui, stage: &str, step: (u32, u32)) -> Ui {
    let effects = ui.craft(Edit::Next);
    let id = ui.take_in(effects)[0];
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    ui.event(Event::Job(job(id, JobStatus::Running, spec)));
    let progress = Progress { job: id, stage: stage.into(), step: Some(step), nodes: step };
    ui.event(Event::Progress(progress));
    ui
}

fn photo(photo: Option<(u32, u32)>) -> Ui {
    let pictures = (1..6).map(|id| job(id, JobStatus::Succeeded, spec("a hill", (900, 700), id)));
    let mut ui = workshop(pictures.collect());
    ui.describe(texture::Message::From(From::Photo));
    if let Some((width, height)) = photo {
        let size = Measured::Known(width, height);
        ui.craft(Edit::Imported(Ok(Source { path: "inputs/ab.png".into(), size })));
    }
    ui
}

fn change(message: finish::Message) -> Edit {
    Edit::Finish(message)
}

fn exporting(mut ui: Ui, job: JobId, profile: ExportProfile, target: &str) -> Ui {
    let folder = Path::new("/home/me/games/castle/materials");
    ui.send(Message::Export(export::Message::Folder(folder.to_string_lossy().into())));
    ui.send(Message::Export(export::Message::Profile(profile)));
    ui.craft(Edit::Next);
    let folder = folder.join(target);
    let files = ["a", "b", "c", "d"].map(|file| folder.join(file)).into();
    ui.event(Event::Exported { job, profile, result: Export::Done { folder, files } });
    ui
}

fn library_with(select: JobId) -> Ui {
    let mut jobs = castle();
    jobs.extend((0..4).map(|i| {
        job(-i, JobStatus::Succeeded, spec("Rolling hills at dusk", (1360, 768), 30 + i))
    }));
    let mut ui = real(workshop(jobs));
    ui.send(Message::Go(Page::Library));
    ui.send(Message::Library(library::Message::Click(select)));
    ui
}

/// Built one after the other, because their files take a moment.
pub fn screens() -> Vec<(&'static str, fn() -> Ui)> {
    vec![
        ("mat-01-empty", || workshop(Vec::new())),
        ("mat-02-textures-working", || {
            let mut ui = workshop(Vec::new());
            ui.describe(texture::Message::Example("Old red bricks with light mortar"));
            working(ui, "Paint the texture", (2, 3))
        }),
        ("mat-03-textures-done", || {
            let mut ui = real(workshop(Vec::new()));
            ui.describe(texture::Message::Kind(Surface::Wall));
            ui.describe(texture::Message::Example("Old red bricks with light mortar"));
            let effects = ui.craft(Edit::Next);
            for id in ui.take_in(effects) {
                let spec = ui.state.jobs.get(id).unwrap().spec.clone();
                ui.event(Event::Job(super::materials::done(id, spec)));
            }
            ui
        }),
        ("mat-04-photo", || photo(None)),
        ("mat-05-photo-chosen", || photo(Some((3000, 2000)))),
        ("mat-06-photo-small", || photo(Some((500, 400)))),
        ("mat-07-maps-start", || after(4, vec![Edit::Pick(2)])),
        ("mat-08-maps-once", || after(4, vec![Edit::Pick(2), Edit::Repeated(false)])),
        ("mat-09-maps-working", || {
            working(after(4, vec![Edit::Pick(2)]), "Find the relief", (2, 3))
        }),
        ("mat-10-out-of-memory", || {
            let mut ui = after(4, vec![Edit::Pick(2), Edit::Detail(Detail::Double)]);
            let spec = enqueued(ui.craft(Edit::Next)).remove(0);
            ui.event(Event::Job(failed(5, ErrorKind::OutOfMemory, spec)));
            ui
        }),
        ("mat-11-finish", || after(5, vec![])),
        ("mat-12-finish-block", || {
            let size = change(finish::Message::Size("1.25".into()));
            after(5, vec![Edit::Body(Body::Block), size])
        }),
        ("mat-13-finish-ground", || {
            let metal = change(finish::Message::Metal(Metal::All));
            let deep = change(finish::Message::Relief(200));
            after(5, vec![Edit::Body(Body::Ground), metal, deep])
        }),
        ("mat-14-map-menu", || {
            let mut ui = after(5, vec![]);
            ui.send(Message::OpenMenu(Menu::Map));
            ui
        }),
        ("mat-15-map-relief", || after(6, vec![Edit::Alone(Some(Map::Relief))])),
        ("mat-16-map-gaps", || after(6, vec![Edit::Alone(Some(Map::Gaps)), Edit::Repeated(false)])),
        ("mat-17-finished", || after(9, vec![Edit::Open(6)])),
        ("mat-18-exported", || {
            let ui = after(9, vec![Edit::Open(6), Edit::Show(Step::Export)]);
            exporting(ui, 6, ExportProfile::Godot, "old_bricks_godot")
        }),
        ("mat-19-damaged", || {
            let mut ui = workshop_after(6);
            let solid = ui.state.stage_solid().unwrap();
            let reason = "The pictures of this material are damaged. Make it again.";
            ui.craft(Edit::Loaded(solid, Err(reason.into())));
            ui
        }),
        ("mat-24-size-wrong", || {
            let size = change(finish::Message::Size("nothing".into()));
            after(5, vec![size, change(finish::Message::Name(String::new()))])
        }),
        ("mat-25-relief-ground-1x", || {
            after(8, vec![Edit::Open(8), Edit::Show(Step::Finish), Edit::Body(Body::Ground)])
        }),
        ("mat-20-opening", || workshop_after(6)),
        ("mat-21-no-tools", || {
            let mut ui = after(5, vec![]);
            ui.event(Event::Tools(false));
            ui
        }),
        ("mat-22-models-missing", || {
            let mut ui = Ui::ready(Vec::new());
            ui.send(Message::Go(Page::Materials));
            ui.describe(texture::Message::From(From::Photo));
            ui
        }),
        ("mat-23-long-name", || {
            let mut ui = workshop(Vec::new());
            ui.describe(texture::Message::Kind(Surface::Fabric));
            ui.describe(texture::Message::Example(
                "Very coarse grey linen that was washed many times and has visible knots, folds \
                 and a few loose threads everywhere",
            ));
            ui.describe(texture::Message::Images(1));
            for _ in 0..2 {
                let effects = ui.craft(Edit::Next);
                let id = ui.take_in(effects)[0];
                let spec = ui.state.jobs.get(id).unwrap().spec.clone();
                ui.event(Event::Job(super::materials::done(id, spec)));
            }
            ui
        }),
        ("mat-30-pieces-no-material", || {
            changed(workshop(Vec::new()), vec![Edit::Tab(Tab::Pieces)])
        }),
        ("mat-31-pieces-choose", || after(9, vec![Edit::Tab(Tab::Pieces)])),
        ("mat-32-pieces-chosen", || {
            let walls = Edit::Cover(kit::Part::Walls, Some(6));
            after(9, vec![Edit::Tab(Tab::Pieces), walls])
        }),
        ("mat-33-pieces-settings", || {
            let walls = Edit::Cover(kit::Part::Walls, Some(6));
            let grid = Edit::Kit(kit::Message::Grid("3".into()));
            let ramp = Edit::Kit(kit::Message::Toggle(lp_core::material::Piece::Ramp));
            after(9, vec![Edit::Tab(Tab::Pieces), walls, Edit::Next, grid, ramp])
        }),
        ("mat-34-pieces-working", || {
            let walls = Edit::Cover(kit::Part::Walls, Some(6));
            let ui = after(9, vec![Edit::Tab(Tab::Pieces), walls, Edit::Next]);
            working(ui, "Build the pieces", (1, 2))
        }),
        ("mat-35-pieces-sample", || after(10, vec![])),
        ("mat-36-pieces-apart", || {
            let view = lp_viewport::View { collision: true, ..Default::default() };
            after(10, vec![Edit::Apart(true), Edit::View(view)])
        }),
        ("mat-37-pieces-exported", || {
            let ui = after(10, vec![Edit::ShowKit(kit::Step::Export)]);
            exporting(ui, 10, ExportProfile::Unity, "castle_unity")
        }),
        ("mat-40-library", || library_with(6)),
        ("mat-41-library-texture", || library_with(2)),
        ("mat-42-library-pieces", || library_with(10)),
        ("mat-43-library-menu", || {
            let mut ui = library_with(0);
            ui.send(Message::OpenMenu(Menu::More));
            ui
        }),
    ]
}

/// Files that belong together are loaded in 3D without an error.
#[test]
fn materials_and_pieces_are_shown_in_3d() {
    let ui = after(9, vec![Edit::Open(6)]);
    assert_eq!(ui.state.stage_problem(), None);
    let (model, is_current) = ui.state.stage_surface().unwrap();
    assert!(is_current);
    assert_eq!(model.levels().len(), Body::ALL.len());
    let mut ui = after(10, vec![]);
    let (sample, _) = ui.state.stage_surface().unwrap();
    let [width, height, depth] = sample.levels()[0].size;
    // A corner of two storeys on a grid of 4 m. The ramp stands in front of it.
    assert!((width - 8.2).abs() < 0.3 && (height - 6.2).abs() < 0.3, "{width} {height}");
    assert!((depth - 12.0).abs() < 0.3, "{depth}");
    ui.craft(Edit::Apart(true));
    let (pieces, is_current) = ui.state.stage_surface().unwrap();
    assert!(is_current && pieces.levels()[0].size[0] > width);
}
