//! The way from words to a material and to building pieces.

use std::path::PathBuf;

use iced::keyboard::Key as Pressed;
use iced::keyboard::Modifiers;
use iced::keyboard::key::Named;
use lp_core::api::Export;
use lp_core::material::{
    BASE_COLOR, HEIGHT, Metal, NORMAL, OCCLUSION, ORM, PIECES, Piece, ROUGHNESS,
};
use lp_core::{ExportProfile, ParamValue};
use lp_viewport::{Body, Camera};

use super::*;
use crate::state::actions::{Action, On};
use crate::state::create::{Measured, Source};
use crate::state::export::{self, ExportState};
use crate::state::library::{self, Show};
use crate::state::materials::item::Kind as Made;
use crate::state::materials::kit::{self, Part, Pivot};
use crate::state::materials::texture::{self, From, Kind as Surface, Way};
use crate::state::materials::{Blocked, Detail, Map, Message as Edit, Solid, Step, Tab, finish};
use crate::state::studio::ModelNext;
use crate::state::{Dialog, Page};

impl Ui {
    pub fn craft(&mut self, message: Edit) -> Vec<Effect> {
        self.send(Message::Materials(message))
    }

    pub fn describe(&mut self, message: texture::Message) {
        self.craft(Edit::Texture(message));
    }

    /// Accepts everything that was enqueued and returns the ids.
    pub fn take_in(&mut self, effects: Vec<Effect>) -> Vec<JobId> {
        let next = self.state.jobs.iter().map(|job| job.id).max().unwrap_or(0) + 1;
        let add = |(spec, id)| {
            self.event(Event::Job(job(id, JobStatus::Queued, spec)));
            id
        };
        enqueued(effects).into_iter().zip(next..).map(add).collect()
    }

    fn complete_job(&mut self, id: JobId) -> Vec<Effect> {
        let spec = self.state.jobs.get(id).unwrap().spec.clone();
        self.event(Event::Job(done(id, spec)))
    }

    /// Presses the main button and lets its only job finish.
    fn craft_next(&mut self) -> JobId {
        let effects = self.craft(Edit::Next);
        let ids = self.take_in(effects);
        assert_eq!(ids.len(), 1, "blocked by {:?}", self.state.materials_blocked());
        self.complete_job(ids[0]);
        ids[0]
    }

    fn param(&self, id: JobId, name: &str) -> Option<ParamValue> {
        self.state.jobs.get(id).unwrap().spec.params.get(name).cloned()
    }
}

fn text(value: &str) -> ParamValue {
    ParamValue::Text(value.into())
}

/// A finished job with the files that its workflow makes.
pub fn done(id: JobId, spec: JobSpec) -> Job {
    let mut job = job(id, JobStatus::Succeeded, spec);
    let names: &[&str] = match Item::of(&job).map(|item| item.kind) {
        Some(Made::Maps) => &[BASE_COLOR, NORMAL, HEIGHT, ROUGHNESS, OCCLUSION],
        Some(Made::Material) => &[BASE_COLOR, NORMAL, ORM, HEIGHT],
        Some(Made::Pieces) => &["sample", "pieces"],
        _ => return job,
    };
    let kind = if job.spec.workflow == PIECES { "glb" } else { "png" };
    let folder = if kind == "glb" { "models" } else { "images" };
    job.outputs = names.iter().map(|name| format!("{folder}/{id}-{name}.{kind}").into()).collect();
    job
}

/// Everything is installed, and the Materials page is open.
pub fn workshop(jobs: Vec<Job>) -> Ui {
    let mut ui = Ui::complete(jobs);
    ui.send(Message::Go(Page::Materials));
    ui
}

/// Two materials and a set of pieces that uses both:
///
/// 1 to 4: brick textures; 5: maps of the second one; 6: the finished bricks; 7: a texture of
/// cobblestones; 8 and 9: its maps in 2K and the finished cobblestones; 10: the pieces.
pub fn castle() -> Vec<Job> {
    let mut ui = workshop(Vec::new());
    ui.describe(texture::Message::Kind(Surface::Wall));
    ui.describe(texture::Message::Example("Old red bricks with light mortar"));
    let effects = ui.craft(Edit::Next);
    for id in ui.take_in(effects) {
        ui.complete_job(id);
    }
    ui.craft(Edit::Pick(2));
    ui.craft_next();
    ui.craft(Edit::Next);
    ui.craft(Edit::Finish(finish::Message::Name("Old bricks".into())));
    ui.craft(Edit::Finish(finish::Message::UsualSize("1")));
    ui.craft_next();

    ui.craft(Edit::New);
    ui.describe(texture::Message::Example("Grey cobblestones with moss"));
    ui.describe(texture::Message::Images(1));
    ui.craft_next();
    ui.craft(Edit::Detail(Detail::Double));
    ui.craft_next();
    ui.craft(Edit::Next);
    ui.craft(Edit::Finish(finish::Message::Name("Cobblestones".into())));
    ui.craft_next();

    ui.craft(Edit::Tab(Tab::Pieces));
    ui.craft(Edit::Cover(Part::Walls, Some(6)));
    ui.craft(Edit::Cover(Part::Floors, Some(9)));
    ui.craft(Edit::Next);
    ui.craft(Edit::Kit(kit::Message::Name("Castle".into())));
    assert_eq!(ui.craft_next(), 10);
    ui.state.jobs.iter().cloned().collect()
}

fn castle_until(last: JobId) -> Vec<Job> {
    castle().into_iter().filter(|job| job.id <= last).collect()
}

pub fn workshop_after(last: JobId) -> Ui {
    workshop(castle_until(last))
}

#[test]
fn from_words_to_a_material_in_a_game_engine() {
    let mut ui = workshop(Vec::new());
    assert!(ui.shows("First, a texture"));
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::NoWords));
    ui.click("Wall");
    ui.click("Example: bricks");
    let effects = ui.click("Make 4 textures");
    let specs = enqueued(effects.clone());
    assert_eq!(specs.len(), 4);
    assert!(specs.iter().all(|spec| spec.workflow == "text_to_texture"));
    assert_eq!(specs[0].params["tile_y"], ParamValue::Bool(true));
    let ids = ui.take_in(effects);
    ui.complete_job(ids[1]);
    assert_eq!(ui.state.materials.step, Step::Texture, "the user chooses");
    assert!(ui.shows("Click the texture that you like best"));

    // The first look at a texture is whether its edges fit.
    ui.craft(Edit::Pick(ids[1]));
    assert_eq!(ui.state.materials.step, Step::Maps);
    let key = ui.state.stage_key().unwrap();
    assert!(matches!(&key, Key::Repeated { file, sideways: false } if file.ends_with("2.png")));
    assert!(ui.state.images.picture(&key).is_some());
    ui.click("1 × 1");
    assert!(matches!(ui.state.stage_key(), Some(Key::File(_, Quality::Full))));

    let effects = ui.click("Make 1K maps");
    let maps = ui.take_in(effects)[0];
    assert_eq!(ui.state.jobs.get(maps).unwrap().spec.workflow, "texture_to_maps");
    assert_eq!(ui.param(maps, "image"), Some(text("images/2.png")));
    assert_eq!(ui.param(maps, "prompt"), None, "that workflow has no such setting");
    let effects = ui.complete_job(maps);
    assert!(effects.iter().any(|effect| matches!(effect, Effect::LoadSolid(_))));
    assert_eq!(ui.state.maps_next(), ModelNext::Continue);
    ui.click("Next: Finish");

    ui.craft(Edit::Finish(finish::Message::Name(" - ".into())));
    assert!(ui.shows("Files are called material"));
    ui.craft(Edit::Finish(finish::Message::Name("Old red bricks with light mortar".into())));
    ui.click("Grey parts");
    ui.craft(Edit::Finish(finish::Message::Relief(150)));
    ui.craft(Edit::Finish(finish::Message::Gloss(-20)));
    let look = ui.state.stage_view().look.unwrap();
    assert_eq!((look.relief, look.gloss, look.metal), (1.5, -0.2, Metal::GreyParts));
    let effects = ui.click("Save the material");
    let material = ui.take_in(effects)[0];
    for (name, value) in [
        ("base_color", text("images/5-base_color.png")),
        ("occlusion", text("images/5-occlusion.png")),
        ("name", text("old_red_bricks_with_light_mortar")),
        ("size", ParamValue::Float(2.0)),
        ("relief", ParamValue::Float(1.5)),
        ("metal", text("grey_parts")),
    ] {
        assert_eq!(ui.param(material, name), Some(value), "{name}");
    }
    ui.complete_job(material);
    ui.click("Next: Export");
    assert_eq!(ui.state.stage_view().look, None, "the finished files have everything in them");

    let picks = ui.click("Choose a folder");
    assert!(matches!(picks[..], [Effect::PickFolder(None)]));
    ui.send(Message::Export(export::Message::FolderPicked("/home/me/game".into())));
    assert!(ui.shows("level blocks"), "it says what Godot gets");
    let sent = commands(ui.click("Export for Godot"));
    let folder = PathBuf::from("/home/me/game");
    let profile = ExportProfile::Godot;
    let movements = Vec::new();
    assert_eq!(
        sent,
        [Command::Export { job: material, profile, folder, movements, replace: false }]
    );
    let result = Export::Done { folder: "/home/me/game/a".into(), files: vec!["b".into()] };
    ui.event(Event::Exported { job: material, profile, result });
    assert!(matches!(ui.state.export_state(), Some(ExportState::Done { .. })));
    assert!(ui.shows("1 file in a"));
}

#[test]
fn everything_comes_back_after_a_restart() {
    let mut ui = workshop_after(10);
    let page = &ui.state.materials;
    assert_eq!((page.tab, page.kit_step, page.built), (Tab::Pieces, kit::Step::Pieces, Some(10)));
    assert_eq!((page.kit.walls, page.kit.floors), (Some(6), Some(9)));
    assert_eq!(ui.state.kit_next(), ModelNext::Continue, "these pieces exist already");
    assert_eq!(page.material, Some(9), "the other side of the page has the newest material");

    // Each result leads back to its own settings.
    ui.craft(Edit::Open(6));
    let page = &ui.state.materials;
    assert_eq!((page.tab, page.step), (Tab::Material, Step::Finish));
    assert_eq!((page.texture, page.maps, page.material), (Some(2), Some(5), Some(6)));
    assert_eq!((page.finish.name.as_str(), page.finish.size.as_str()), ("Old bricks", "1"));
    assert_eq!(
        (page.form.kind, page.form.text().as_str()),
        (Surface::Wall, "Old red bricks with light mortar")
    );
    assert_eq!(ui.state.textures().len(), 4, "the other textures are there to choose from again");
    assert_eq!(ui.state.finish_next(), ModelNext::Continue);
    ui.craft(Edit::Open(8));
    assert_eq!(ui.state.materials.detail, Detail::Double);
    assert_eq!(ui.state.maps_next(), ModelNext::Continue, "the same texture, prompt and seed");
    ui.craft(Edit::Open(4));
    let page = &ui.state.materials;
    assert_eq!((page.step, page.texture, page.maps), (Step::Maps, Some(4), None));
}

#[test]
fn versions_that_exist_are_shown_instead_of_made_again() {
    let mut ui = workshop_after(6);
    ui.craft(Edit::Open(5));
    ui.craft(Edit::Finish(finish::Message::Relief(50)));
    assert_eq!(ui.state.finish_next(), ModelNext::Make);
    let flat = ui.craft_next();
    assert_eq!(ui.state.materials.material, Some(flat));
    ui.craft(Edit::Finish(finish::Message::Relief(100)));
    assert_eq!(ui.state.finish_next(), ModelNext::Show(6));
    ui.click("Show this version");
    assert_eq!(ui.state.materials.material, Some(6));

    ui.craft(Edit::Show(Step::Maps));
    ui.click("2K");
    let large = ui.craft_next();
    let page = &ui.state.materials;
    assert_eq!((page.maps, page.material), (Some(large), None), "it has to be saved again");
    assert_eq!(page.finish.name, "Old bricks", "but what was typed stays");
    ui.craft(Edit::Detail(Detail::Single));
    assert_eq!(ui.state.maps_next(), ModelNext::Show(5));
}

#[test]
fn a_photo_is_painted_anew_or_repaired() {
    let mut ui = workshop(vec![job(1, JobStatus::Succeeded, spec("a wall", (900, 700), 3))]);
    ui.click("Use a photo");
    assert!(matches!(ui.click("Choose a file")[..], [Effect::PickPhoto]));
    let effects = ui.craft(Edit::Import("/home/me/wall.jpg".into()));
    assert!(matches!(&effects[..], [.., Effect::ImportPhoto(_)]), "{effects:?}");
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::Opening));
    let source = Source { path: "inputs/ab.png".into(), size: Measured::Known(3000, 2000) };
    ui.craft(Edit::Imported(Ok(source)));
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::NoWords));
    ui.describe(texture::Message::Example("plaster"));
    ui.click("Repair the edges");
    ui.click("Only sideways");
    ui.describe(texture::Message::Images(1));
    let effects = ui.click("Make a texture");
    let id = ui.take_in(effects)[0];
    let made = ui.state.jobs.get(id).unwrap().spec.clone();
    assert_eq!(made.workflow, "repair_texture");
    assert_eq!(made.params["prompt"], text("plaster"));
    assert_eq!(made.params["tile_y"], ParamValue::Bool(false));
    ui.complete_job(id);
    assert_eq!(ui.state.materials.step, Step::Maps, "there is nothing to choose from");
    assert!(matches!(ui.state.stage_key(), Some(Key::Repeated { sideways: true, .. })));
    let maps = ui.craft_next();
    assert_eq!(ui.param(maps, "tile_y"), Some(ParamValue::Bool(false)));

    // A picture from the library brings its description along.
    let effects = ui.send(Message::Act(On { action: Action::MakeTexture, job: 1 }));
    drop(effects);
    let page = &ui.state.materials;
    assert_eq!(
        (ui.state.page, page.step, page.form.from),
        (Page::Materials, Step::Texture, From::Photo)
    );
    assert_eq!((page.form.way, page.form.text().as_str()), (Way::Repair, "a wall"));
    assert_eq!(page.form.photo.as_ref().unwrap().path, "images/1.png");
}

#[test]
fn missing_models_and_tools_are_offered_where_they_are_needed() {
    let mut ui = Ui::ready(castle_until(4));
    ui.send(Message::Go(Page::Materials));
    ui.craft(Edit::Show(Step::Texture));
    ui.describe(texture::Message::From(From::Photo));
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::Models("photo_to_texture")));
    assert!(ui.shows("is needed first"));
    ui.craft(Edit::Pick(1));
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::Models("texture_to_maps")));
    let sent = commands(ui.send(Message::DownloadMissing));
    assert!(sent.iter().all(|command| matches!(command, Command::DownloadModel(_))));
    assert!(!sent.is_empty());

    let mut ui = workshop_after(5);
    ui.event(Event::Tools(false));
    ui.craft(Edit::Finish(finish::Message::Relief(10)));
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::Tools));
    assert!(ui.shows("Run the setup again"));
}

#[test]
fn large_maps_fall_back_to_small_ones() {
    let mut ui = workshop_after(4);
    ui.craft(Edit::Pick(1));
    ui.click("2K");
    let effects = ui.craft(Edit::Next);
    let id = ui.take_in(effects)[0];
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::Working));
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    assert!(matches!(&spec.params["prompt"], ParamValue::Text(text) if text.contains("bricks")));
    ui.event(Event::Job(failed(id, ErrorKind::OutOfMemory, spec)));
    assert!(ui.shows("Not enough graphics memory"));
    let small = enqueued(ui.click("Make it in 1K instead"));
    assert_eq!(small.len(), 1);
    assert_eq!(small[0].workflow, "texture_to_maps");
    assert_eq!(small[0].params["image"], text("images/1.png"));

    // What failed can be put aside.
    let mut ui = workshop_after(5);
    ui.craft(Edit::Finish(finish::Message::Gloss(5)));
    let effects = ui.craft(Edit::Next);
    let id = ui.take_in(effects)[0];
    let spec = ui.state.jobs.get(id).unwrap().spec.clone();
    ui.event(Event::Job(failed(id, ErrorKind::Other, spec)));
    assert!(ui.shows("The material could not be saved"));
    ui.click("Back");
    assert!(ui.state.material_failure().is_none());
}

#[test]
fn pieces_fit_the_grid() {
    let mut ui = workshop(Vec::new());
    ui.click("Building pieces");
    assert!(ui.shows("First you need a material"));
    ui.click("Make a material");
    assert_eq!(ui.state.materials.tab, Tab::Material);

    let mut ui = workshop_after(9);
    ui.craft(Edit::Tab(Tab::Pieces));
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::NoWalls));
    ui.craft(Edit::Cover(Part::Walls, Some(6)));
    assert_eq!(ui.state.materials.kit.name, "Old bricks");
    ui.click("Next: Pieces");
    ui.craft(Edit::Kit(kit::Message::Grid("1.5".into())));
    assert!(ui.shows("The wall texture will be 0.75 m instead of 1.0 m wide"));
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::Steep));
    ui.craft(Edit::Kit(kit::Message::Grid("2".into())));
    assert!(!ui.shows("The wall texture will be"));
    assert!(ui.shows("The way up rises 58 degrees"));
    assert!(ui.shows("A grid of 4 m makes it"));
    ui.click("Choose none");
    assert_eq!(ui.state.materials_blocked(), Some(Blocked::NoPieces));
    for piece in ["Stairs", "Wall"] {
        ui.click(piece);
    }
    ui.click("Middle");
    let effects = ui.click("Build the pieces");
    let id = ui.take_in(effects)[0];
    for (name, value) in [
        ("pieces", Some(text("wall,stairs"))),
        ("pivot", Some(text("center"))),
        ("grid", Some(ParamValue::Float(2.0))),
        ("wall_orm", Some(text("images/6-orm.png"))),
        ("wall_size", Some(ParamValue::Float(1.0))),
        ("floor_orm", None),
    ] {
        assert_eq!(ui.param(id, name), value, "{name}");
    }
    // Nothing else is being loaded any more.
    ui.state.materials.solids = Default::default();
    let effects = ui.complete_job(id);
    let loads = |effects: &[Effect], end: &str| {
        effects.iter().any(
            |effect| matches!(effect, Effect::LoadSolid(Solid::Pieces(file)) if file.ends_with(end)),
        )
    };
    assert!(loads(&effects, "10-sample.glb"), "{effects:?}");
    ui.craft(Edit::Apart(true));
    assert_eq!(
        ui.state.stage_solid(),
        Some(Solid::Pieces(ui.state.absolute("models/10-pieces.glb")))
    );
    ui.click("Next: Export");
    ui.send(Message::Export(export::Message::Profile(ExportProfile::Unity)));
    assert!(ui.shows("An FBX for each piece"));

    ui.craft(Edit::ShowKit(kit::Step::Pieces));
    ui.craft(Edit::Kit(kit::Message::Pivot(Pivot::Corner)));
    ui.craft(Edit::Kit(kit::Message::Toggle(Piece::Ramp)));
    assert_eq!(ui.state.kit_next(), ModelNext::Make);
}

#[test]
fn the_stage_shows_the_material_and_each_of_its_maps() {
    let mut ui = workshop_after(6);
    let solid = ui.state.stage_solid().unwrap();
    assert!(matches!(&solid, Solid::Surface(_, size) if *size == 1.0));
    // The size on the stage follows when it is typed completely.
    ui.craft(Edit::Finish(finish::Message::Size("1.5".into())));
    assert_eq!(ui.state.stage_solid(), Some(solid));
    assert!(ui.shows("Press Enter to see this size"));
    ui.craft(Edit::Finish(finish::Message::ShowSize));
    assert!(matches!(ui.state.stage_solid(), Some(Solid::Surface(_, size)) if size == 1.5));

    for (map, file) in [
        (Map::Colour, "5-base_color.png"),
        (Map::Relief, "5-normal.png"),
        (Map::Height, "5-height.png"),
        (Map::Roughness, "5-roughness.png"),
        (Map::Gaps, "5-occlusion.png"),
    ] {
        ui.craft(Edit::Alone(Some(map)));
        assert!(ui.state.stage_picture().unwrap().ends_with(file), "{map:?}");
    }
    ui.click("Ground");
    assert_eq!(ui.state.stage_picture(), None);
    assert_eq!(ui.state.materials.looking.camera, Camera::at_body(Body::Ground));
    assert_eq!(ui.state.stage_view().level, Body::Ground.level());
    ui.click("Block");
    assert_eq!(ui.state.materials.looking.camera, Camera::default());
    ui.craft(Edit::Show(Step::Export));
    ui.craft(Edit::Alone(Some(Map::Relief)));
    assert!(ui.state.stage_picture().unwrap().ends_with("6-normal.png"), "with its relief");
}

#[test]
fn the_library_has_materials_as_single_items() {
    let mut jobs = castle();
    jobs.push(job(-1, JobStatus::Succeeded, spec("a hill", (1024, 1024), 3)));
    let mut ui = workshop(jobs);
    ui.send(Message::Go(Page::Library));
    let show = |ui: &mut Ui, show| {
        ui.send(Message::Library(library::Message::Show(show)));
        ui.state.library.shown.len()
    };
    assert_eq!(show(&mut ui, Show::All), 11);
    assert_eq!(show(&mut ui, Show::Pictures), 1);
    assert_eq!(show(&mut ui, Show::Models), 0);
    assert_eq!(show(&mut ui, Show::Materials), 10);
    ui.send(Message::Library(library::Message::Click(6)));
    assert!(ui.shows("Old bricks") && ui.shows("Real width") && ui.shows("Show the maps"));
    ui.click("Open in Materials");
    assert_eq!((ui.state.page, ui.state.materials.material), (Page::Materials, Some(6)));

    ui.send(Message::Act(On { action: Action::Delete, job: 6 }));
    assert!(matches!(ui.state.dialog, Some(Dialog::DeleteResults(_))));
    assert!(ui.shows("Delete this material?") && ui.shows("Something else was made from it"));
    assert!(ui.shows("The files are deleted"));
    ui.event(Event::JobRemoved(6));
    let page = &ui.state.materials;
    assert_eq!((page.material, page.maps, page.kit.walls), (None, Some(5), None));
    ui.craft(Edit::Tab(Tab::Pieces));
    assert_eq!(ui.state.materials.built, Some(10), "the pieces are still there");
    assert_eq!(ui.state.materials_blocked(), None);
}

#[test]
fn deleting_a_texture_keeps_what_was_made_from_it() {
    let mut ui = workshop_after(6);
    ui.event(Event::JobRemoved(2));
    let page = &ui.state.materials;
    assert_eq!((page.texture, page.maps, page.material), (None, Some(5), Some(6)));
    assert_eq!(ui.state.finish_next(), ModelNext::Continue);
    assert_eq!(ui.state.maps_next(), ModelNext::Continue);
    ui.craft(Edit::Show(Step::Maps));
    ui.click("2K");
    assert_eq!(ui.state.materials_blocked(), None, "the maps are still on the page");
    ui.event(Event::JobRemoved(5));
    ui.event(Event::JobRemoved(6));
    assert_eq!(ui.state.materials.step, Step::Texture);
}

#[test]
fn results_are_followed_only_while_the_user_waits_for_them() {
    let mut ui = workshop_after(5);
    ui.craft(Edit::Show(Step::Maps));
    ui.click("2K");
    let effects = ui.craft(Edit::Next);
    let id = ui.take_in(effects)[0];
    ui.craft(Edit::Open(4));
    ui.complete_job(id);
    let page = &ui.state.materials;
    assert_eq!((page.texture, page.maps), (Some(4), None), "it stays where the user went");
    assert!(ui.state.toasts.iter().any(|toast| toast.text.contains("are finished")));
    assert!(ui.state.material_ends().iter().any(|job| job.id == id));
    assert!(ui.state.material_ends().iter().all(|job| job.id != 2), "it was continued");
}

#[test]
fn the_keyboard_works_on_the_page() {
    let mut ui = workshop_after(9);
    let press = |key: Pressed| {
        let ignored = iced::event::Status::Ignored;
        crate::app::shortcut(&key, Modifiers::empty(), ignored).expect("a shortcut")
    };
    let before = ui.state.materials.looking.camera;
    ui.send(press(Pressed::Character("+".into())));
    assert_ne!(ui.state.materials.looking.camera, before);
    ui.send(press(Pressed::Character("0".into())));
    assert_eq!(ui.state.materials.looking.camera, before);
    let shown = ui.state.material_on_page().unwrap().id;
    ui.send(press(Pressed::Named(Named::ArrowRight)));
    assert_ne!(ui.state.material_on_page().unwrap().id, shown);
    ui.send(press(Pressed::Named(Named::ArrowLeft)));
    assert_eq!(ui.state.material_on_page().unwrap().id, shown);
    // Ctrl + Enter is the main button.
    ui.craft(Edit::Finish(finish::Message::Gloss(30)));
    assert_eq!(enqueued(ui.send(Message::Generate)).len(), 1);
}
