//! The real UI code and the real engine together, without a window. Needs the GPU:
//!
//! `LOCALPIPE_LIVE_ROOT=<folder> LOCALPIPE_SCREENS=<folder> cargo test -p localpipe -- --ignored live`
//!
//! The live root is a project folder whose `library` is temporary; links to the rest are fine.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use lp_core::api::UiLink;
use lp_core::movement::USUAL;
use lp_core::rig::{Joint, Pose};
use lp_core::{ExportProfile, Movement};
use lp_viewport::{Body, JointEvent, View};

use super::*;
use crate::backend::Backend;
use crate::effects::{self, import, model};
use crate::state::actions::{Action, On};
use crate::state::create::Message as Edit;
use crate::state::export::{self, ExportState};
use crate::state::materials::{self, Message as Material, finish, kit, texture};
use crate::state::studio::shape::{self, Quality as Level};
use crate::state::studio::skeleton::Message as Change;
use crate::state::studio::{Message as Step3d, Step, prepare};
use crate::state::workflow::Use;
use crate::state::{Page, mask};

struct Live {
    ui: Ui,
    link: UiLink,
    backend: Backend,
    screens: PathBuf,
    previews: usize,
}

impl Live {
    fn start() -> Self {
        let folder =
            |name| PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("set {name}")));
        let paths = ProjectPaths::new(folder("LOCALPIPE_LIVE_ROOT"));
        let engine_paths = paths.clone();
        let (backend, link) =
            Backend::spawn(move |link| lp_engine::run(engine_paths, link)).unwrap();
        let mut ui = Ui::new();
        ui.state.paths = paths;
        let mut live =
            Self { ui, link, backend, screens: folder("LOCALPIPE_SCREENS"), previews: 0 };
        live.until("engine ready", |s| s.engine == EngineState::Ready);
        live
    }

    fn send(&mut self, message: Message) {
        let effects = self.ui.state.update(message);
        self.carry_out(effects);
    }

    /// Starts what the form or an action describes and waits for its picture.
    fn make(&mut self, name: &str, message: Message) -> Job {
        let before = self.ui.state.jobs.iter().count();
        self.send(message);
        self.until(name, |s| {
            s.jobs.iter().count() > before && s.jobs.iter().all(|j| j.status.is_finished())
        });
        let job = self.ui.state.jobs.iter().max_by_key(|j| j.id).unwrap().clone();
        assert_eq!(job.status, JobStatus::Succeeded, "{name}: {:?}", job.error);
        assert!(self.ui.state.output(&job).unwrap().is_file(), "{name}");
        self.screenshot(&format!("live-{name}"));
        job
    }

    /// Exports what is on the open page for each engine. `start` presses the page's main button.
    fn export_everywhere(&mut self, name: &str, start: Message) {
        let folder = self.screens.join("exports").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        self.send(Message::Export(export::Message::FolderPicked(folder.clone())));
        for profile in ExportProfile::ALL {
            self.send(Message::Export(export::Message::Profile(profile)));
            self.send(start.clone());
            self.until(profile.name(), |s| {
                let exported = s.exports.last.as_ref().filter(|e| e.profile == profile);
                exported.is_some_and(|e| e.state != ExportState::Working)
            });
            let exported = &self.ui.state.exports.last.as_ref().unwrap().state;
            let ExportState::Done { folder: target, files } = exported else {
                panic!("{exported:?}")
            };
            assert!(target.starts_with(&folder) && files.iter().all(|file| file.is_file()));
        }
    }

    fn pixels(&self, job: &Job) -> image::RgbImage {
        image::open(self.ui.state.output(job).unwrap()).unwrap().into_rgb8()
    }

    fn close(mut self) {
        self.send(Message::CloseRequested);
        let closing = Instant::now();
        self.backend.wait(Duration::from_secs(20));
        assert!(
            closing.elapsed() < Duration::from_secs(15),
            "closing took {:?}",
            closing.elapsed()
        );
        println!("closed in {:?}, {} previews", closing.elapsed(), self.previews);
    }

    fn carry_out(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            let answer = match effect {
                Effect::Send(command) => {
                    self.link.commands.send(command).unwrap();
                    continue;
                }
                Effect::LoadImage(key) => {
                    let image = effects::read(&key).unwrap();
                    Message::ImageLoaded(key, Some(shown(image)))
                }
                Effect::DecodePreview(job, bytes) => {
                    self.previews += 1;
                    let image = image::load_from_memory(&bytes).unwrap();
                    Message::PreviewDecoded(job, Some(shown(image)))
                }
                Effect::SaveMask(revision, mask) => {
                    let saved = import::mask(mask.image(), &self.ui.state.paths);
                    Message::MaskSaved(revision, saved)
                }
                Effect::LoadMask(path) => {
                    let mask = image::open(self.ui.state.paths.library().join(&path)).unwrap();
                    Message::MaskLoaded(path, Some(std::sync::Arc::new(mask.into_luma8())))
                }
                Effect::Measure(path) => {
                    let size = image::image_dimensions(self.ui.state.paths.library().join(&path));
                    Message::Measured(path, size.ok())
                }
                Effect::Inspect(path) => {
                    let seen = model::inspect(&self.ui.state.paths.library().join(&path));
                    Message::Studio(Step3d::Inspected(path, seen))
                }
                Effect::LoadModel(path) => {
                    let loaded = model::load(&path);
                    Message::Studio(Step3d::ModelLoaded(path, loaded))
                }
                Effect::GuessJoints(loaded) => {
                    let begin = Instant::now();
                    let guess = loaded.model.guess_joints();
                    println!("joints found in {:?}", begin.elapsed());
                    Message::Studio(Step3d::Guessed(loaded.path, guess))
                }
                Effect::LoadSolid(solid) => {
                    let loaded = effects::surface::load(&solid);
                    Message::Materials(Material::Loaded(solid, loaded))
                }
                Effect::ImportPhoto(file) => {
                    let photo = import::picture(&file, &self.ui.state.paths);
                    Message::Materials(Material::Imported(photo))
                }
                _ => continue,
            };
            let effects = self.ui.state.update(answer);
            self.carry_out(effects);
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&State) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(360);
        while !done(&self.ui.state) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            match self.link.events.try_recv() {
                Ok(event) => {
                    let effects = self.ui.state.update(Message::Backend(vec![event]));
                    self.carry_out(effects);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        println!("{what}");
    }

    fn click(&mut self, text: &str) {
        let effects = self.ui.click(text);
        self.carry_out(effects);
    }

    fn screenshot(&self, name: &str) {
        screens::save(&self.ui, (1440.0, 900.0), None, self.screens.join(format!("{name}.png")));
    }
}

fn shown(image: image::DynamicImage) -> Picture {
    Picture { handle: to_handle(image), _allocation: None }
}

#[test]
#[ignore = "needs the GPU and an installed engine"]
fn live_generate_cancel_and_close() {
    let mut live = Live::start();
    live.ui.write_prompt("Photograph of a red fox resting in autumn leaves, soft morning light");
    live.click("Generate");
    live.until("half way", |s| {
        s.progress.values().any(|p| p.step.is_some_and(|(step, _)| step >= 5))
    });
    live.screenshot("live-running");
    live.until("finished", |s| s.jobs.iter().next().is_some_and(|j| j.status.is_finished()));
    let job = live.ui.state.jobs.iter().next().unwrap().clone();
    assert_eq!(job.status, JobStatus::Succeeded, "{:?}", job.error);
    assert!(live.ui.state.output(&job).unwrap().is_file());
    assert!(live.previews > 0, "no live preview arrived");
    live.screenshot("live-result");

    live.click("Generate");
    live.until("second job running", |s| s.progress.keys().any(|id| *id != job.id));
    live.click("Cancel");
    live.until("cancelled", |s| s.jobs.iter().any(|j| j.status == JobStatus::Cancelled));

    live.close();
}

/// Average difference of the colours in the middle and in a corner of two pictures.
fn differences(before: &image::RgbImage, after: &image::RgbImage) -> (f64, f64) {
    assert_eq!(before.dimensions(), after.dimensions());
    let part = |x: u32, y: u32| {
        let pairs = (0..160).flat_map(|dx| (0..160).map(move |dy| (x + dx, y + dy)));
        let sum: u64 = pairs
            .flat_map(|(x, y)| {
                let (a, b) = (before.get_pixel(x, y).0, after.get_pixel(x, y).0);
                [0, 1, 2].map(|i| u64::from(a[i].abs_diff(b[i])))
            })
            .sum();
        sum as f64 / (160.0 * 160.0 * 3.0)
    };
    (part(before.width() / 2 - 80, before.height() / 2 - 80), part(0, 0))
}

#[test]
#[ignore = "needs the GPU and an installed engine"]
fn live_pictures_from_pictures() {
    let act = |action, job: &Job| Message::Act(On { action, job: job.id });
    let mut live = Live::start();
    live.ui.write_prompt("Photograph of a wooden table in a bright kitchen, an empty white plate");
    let first = live.make("first", Message::Generate);
    let original = live.pixels(&first);

    live.send(act(Action::Start(Use::Repaint), &first));
    live.send(Message::Mask(mask::Message::Brush(100)));
    live.send(Message::Mask(mask::Message::Begin { at: (0.4, 0.45), erase: false }));
    live.send(Message::Mask(mask::Message::Move((0.6, 0.6))));
    live.send(Message::Mask(mask::Message::End));
    live.ui.write_prompt(
        "Photograph of a wooden table in a bright kitchen, a tall chocolate cake on a plate",
    );
    live.screenshot("live-mask");
    let repainted = live.make("repainted", Message::Generate);
    assert_eq!(repainted.spec.workflow, "inpaint");
    let (inside, outside) = differences(&original, &live.pixels(&repainted));
    println!("repainted: {inside:.1} inside, {outside:.2} outside");
    assert!(inside > 10.0 && outside < 3.0, "{inside} inside, {outside} outside");

    live.send(act(Action::Start(Use::Edit), &repainted));
    live.ui.write_prompt("Make it night. Two lit candles stand on the table.");
    let edited = live.make("edited", Message::Generate);
    println!(
        "edited with {} in {:?}",
        edited.spec.workflow,
        edited.finished_at.zip(edited.started_at)
    );

    live.send(Message::Create(Edit::RemovePicture(0)));
    live.send(Message::Create(Edit::Model(crate::state::workflow::Base::ZImage)));
    live.send(Message::Create(Edit::AddLora("Z-Detail-Slider.safetensors".into())));
    live.ui.write_prompt("Photograph of an old lighthouse on a cliff, stormy sea");
    let detailed = live.make("lora", Message::Generate);
    assert_eq!(detailed.spec.loras.len(), 1);

    let large = live.make("upscaled", act(Action::Upscale, &detailed));
    let (small, large) = (live.pixels(&detailed), live.pixels(&large));
    assert_eq!(large.dimensions(), (small.width() * 2, small.height() * 2));
    for toast in &live.ui.state.toasts {
        println!("notice: {toast:?}");
    }
    live.close();
}

#[test]
#[ignore = "needs the GPU, an installed engine and the tools for 3D models"]
fn live_words_to_exported_model() {
    let mut live = Live::start();
    let next = || Message::Studio(Step3d::Next);
    live.send(Message::Go(Page::Studio));
    // The page opens with the last object of the library, and keeps its kind for a new one.
    live.send(Message::Studio(Step3d::New));
    live.send(Message::Studio(Step3d::Kind(prepare::Kind::Prop)));
    live.send(Message::Studio(Step3d::Words(Edit::Example(
        "rusty oil lantern with a wire handle",
    ))));
    live.send(Message::Studio(Step3d::Words(Edit::Images(2))));
    let picture = live.make("3d-pictures", next());

    // Choosing a picture starts the cut-out by itself.
    live.make("3d-cut-out", Message::Studio(Step3d::Pick(picture.id)));
    let seen = live.ui.state.studio.cut_out.as_ref().and_then(|input| input.seen()).unwrap();
    assert!(seen.transparent && !seen.cut_off && !seen.empty, "{seen:?}");
    // A good cut-out opens the next step.
    assert_eq!(live.ui.state.studio.step, Step::Model);

    live.send(Message::Studio(Step3d::Shape(shape::Message::Quality(Level::Draft))));
    let draft = live.make("3d-draft", next());
    live.send(Message::Studio(Step3d::Shape(shape::Message::Quality(Level::Standard))));
    let full = live.make("3d-standard", next());
    live.send(Message::Studio(Step3d::Shape(shape::Message::Faces(20_000))));
    let lighter = live.make("3d-lighter", next());
    for job in [&draft, &full, &lighter] {
        println!("{} in {} s", job.spec.workflow, seconds(job));
    }
    assert!(seconds(&lighter) < 30, "the engine did not reuse its earlier steps");

    live.send(next());
    assert_eq!(live.ui.state.studio.step, Step::Prepare);
    let pieces = prepare::Message::Collision(prepare::Collision::Pieces);
    live.send(Message::Studio(Step3d::Prepare(pieces)));
    live.send(Message::Studio(Step3d::Prepare(prepare::Message::Size("0.4".into()))));
    live.make("3d-ready", next());
    let (model, _) = live.ui.state.stage_model().expect("the model is on the stage");
    let size = model.levels()[0].size;
    println!("ready: {:?}, {} collision shapes", model.levels(), model.collision_shapes());
    assert!((size.into_iter().fold(0.0, f32::max) - 0.4).abs() < 0.01, "{size:?}");
    assert!(model.levels().len() > 1 && model.collision_shapes() > 1);
    let shown = View { collision: true, ..View::default() };
    live.send(Message::Studio(Step3d::View(shown)));
    live.screenshot("live-3d-collision");

    live.send(next());
    live.export_everywhere("3d", next());
    live.screenshot("live-3d-exported");
    live.close();
}

#[test]
#[ignore = "needs the GPU, an installed engine and the tools for 3D models"]
fn live_the_other_model_makes_things_that_stand_upright() {
    let mut live = Live::start();
    let next = || Message::Studio(Step3d::Next);
    let shape = |change| Message::Studio(Step3d::Shape(change));
    live.send(Message::Go(Page::Studio));
    live.send(Message::Studio(Step3d::New));
    live.send(Message::Studio(Step3d::Kind(prepare::Kind::Prop)));
    live.send(Message::Studio(Step3d::Words(Edit::Example(
        "wooden ammunition crate with the word POWDER painted on its side, seen from above",
    ))));
    live.send(Message::Studio(Step3d::Words(Edit::Images(1))));
    let picture = live.make("pixal-picture", next());
    live.make("pixal-cut-out", Message::Studio(Step3d::Pick(picture.id)));

    live.send(shape(shape::Message::Sculptor(shape::Sculptor::Pixal)));
    for (quality, name) in [(Level::Draft, "pixal-draft"), (Level::Standard, "pixal-standard")] {
        live.send(shape(shape::Message::Quality(quality)));
        let job = live.make(name, next());
        println!("{} in {} s", job.spec.workflow, seconds(&job));
        assert!(job.spec.workflow.starts_with("image_to_3d_pixal"));
        let file = live.ui.state.paths.library().join(&job.outputs[0]);
        let glb = std::fs::read(file).unwrap();
        let length = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let document: serde_json::Value = serde_json::from_slice(&glb[20..20 + length]).unwrap();
        println!("{name}: {}", document["nodes"]);
        assert!(document["nodes"][0]["rotation"].is_array(), "the crate still leans");
    }

    live.send(next());
    live.make("pixal-ready", next());
    live.send(next());
    live.export_everywhere("pixal", next());
    live.screenshot("live-pixal-exported");
    live.close();
}

#[test]
#[ignore = "needs the GPU, an installed engine and the tools for 3D models"]
fn live_words_to_exported_character() {
    let mut live = Live::start();
    let next = || Message::Studio(Step3d::Next);
    let skeleton = |message| Message::Studio(Step3d::Skeleton(message));
    live.send(Message::Go(Page::Studio));
    // The page opens with the last object of the library.
    live.send(Message::Studio(Step3d::New));
    live.send(Message::Studio(Step3d::Kind(prepare::Kind::Character)));
    live.send(Message::Studio(Step3d::Words(Edit::Example(
        "young explorer with a brown leather jacket, grey trousers and sturdy boots",
    ))));
    live.send(Message::Studio(Step3d::Words(Edit::Images(1))));
    let picture = live.make("character-picture", next());
    live.make("character-cut-out", Message::Studio(Step3d::Pick(picture.id)));
    assert_eq!(live.ui.state.studio.step, Step::Model);
    live.send(Message::Studio(Step3d::Shape(shape::Message::Quality(Level::Standard))));
    let shape = live.make("character-shape", next());
    live.send(next());
    let ready = live.make("character-ready", next());
    println!("shape in {} s, ready in {} s", seconds(&shape), seconds(&ready));

    live.send(next());
    assert_eq!(live.ui.state.studio.step, Step::Skeleton);
    let joints = *live.ui.state.stage_joints().expect("the joints were found");
    assert!(live.ui.state.studio.skeleton.sure, "arms and legs were not recognised");
    live.screenshot("live-character-joints");
    let joint = |live: &Live, joint| live.ui.state.stage_joints().unwrap().get(joint);
    let elbow = joints.get(Joint::LeftElbow);
    let lower = [elbow[0], elbow[1] - 0.1, elbow[2]];
    for event in
        [JointEvent::Choose(Some(Joint::LeftElbow)), JointEvent::Place(Joint::LeftElbow, lower)]
    {
        live.send(skeleton(Change::Joint(event)));
    }
    assert_eq!(joint(&live, Joint::LeftElbow), lower);
    assert!(joint(&live, Joint::RightElbow)[1] < joints.get(Joint::RightElbow)[1] - 0.05);
    live.send(skeleton(Change::Undo));
    assert_eq!(live.ui.state.stage_joints(), Some(&joints));

    let character = live.make("character-skeleton", next());
    println!("skeleton in {} s", seconds(&character));
    let (model, _) = live.ui.state.stage_model().expect("the character is on the stage");
    assert!(model.has_skeleton() && model.levels().len() > 1, "{:?}", model.levels());
    for pose in Pose::ALL {
        live.send(Message::Studio(Step3d::Act(pose.into())));
        live.screenshot(&format!("live-character-{pose:?}").to_lowercase());
    }
    for id in USUAL {
        let movement = Movement::find(id).unwrap();
        live.send(Message::Studio(Step3d::Acts(Some(&movement.group))));
        live.send(Message::Studio(Step3d::Act(movement.into())));
        live.screenshot(&format!("live-character-{id}"));
    }
    live.send(next());
    live.export_everywhere("character", next());
    live.screenshot("live-character-exported");
    live.send(Message::Studio(Step3d::WithSkeleton(false)));
    live.export_everywhere("character-without-skeleton", next());
    live.close();
}

#[test]
#[ignore = "needs the GPU, an installed engine and the tools for 3D models"]
fn live_materials_and_pieces() {
    let mut live = Live::start();
    let page = Message::Materials;
    let texture = |message| page(Material::Texture(message));
    let finish = |message| page(Material::Finish(message));
    let next = || page(Material::Next);
    live.send(Message::Go(Page::Materials));

    // A wall from words, with small maps.
    live.send(texture(texture::Message::Kind(texture::Kind::Wall)));
    live.send(texture(texture::Message::Example("old red bricks with light mortar")));
    live.send(texture(texture::Message::Images(2)));
    let bricks = live.make("material-textures", next());
    live.send(page(Material::Pick(bricks.id)));
    live.screenshot("live-material-repeated");
    let maps = live.make("material-maps", next());
    println!("texture in {} s, 1K maps in {} s", seconds(&bricks), seconds(&maps));
    live.send(next());
    assert_eq!(live.ui.state.materials.step, materials::Step::Finish);
    live.send(finish(finish::Message::Name("Old bricks".into())));
    live.send(finish(finish::Message::UsualSize("1")));
    let wall = live.make("material-wall", next());
    assert_eq!(wall.outputs.len(), 4);
    assert!(live.ui.state.stage_surface().is_some_and(|(_, is_current)| is_current));
    live.send(next());
    live.export_everywhere("material", next());
    live.screenshot("live-material-exported");

    // A floor from a photo, with large maps.
    live.send(page(Material::New));
    live.send(texture(texture::Message::From(texture::From::Photo)));
    live.send(texture(texture::Message::Kind(texture::Kind::Ground)));
    live.send(texture(texture::Message::Example("gravel")));
    let photo = std::env::var_os("LOCALPIPE_PHOTO").expect("set LOCALPIPE_PHOTO to a picture");
    live.send(page(Material::Import(photo.into())));
    live.until("photo", |s| s.materials.form.photo.is_some());
    live.send(texture(texture::Message::Images(1)));
    let gravel = live.make("material-from-photo", next());
    live.send(page(Material::Pick(gravel.id)));
    live.send(page(Material::Detail(materials::Detail::Double)));
    let maps = live.make("material-maps-2k", next());
    println!("texture from a photo in {} s, 2K maps in {} s", seconds(&gravel), seconds(&maps));
    assert_eq!(live.pixels(&maps).dimensions(), (2048, 2048));
    live.send(next());
    live.send(finish(finish::Message::Name("Gravel".into())));
    live.send(finish(finish::Message::UsualSize("2")));
    let floor = live.make("material-floor", next());
    live.send(page(Material::Body(Body::Ground)));
    live.screenshot("live-material-ground");

    // A set of building pieces with both.
    live.send(page(Material::Tab(materials::Tab::Pieces)));
    live.send(page(Material::Cover(kit::Part::Walls, Some(wall.id))));
    live.send(page(Material::Cover(kit::Part::Floors, Some(floor.id))));
    live.send(next());
    let pieces = live.make("pieces", next());
    println!("pieces in {} s", seconds(&pieces));
    let (house, _) = live.ui.state.stage_surface().expect("the building is on the stage");
    assert!((house.levels()[0].size[1] - 6.2).abs() < 0.1, "{:?}", house.levels());
    assert!(house.collision_shapes() > 10);
    live.send(page(Material::Apart(true)));
    live.screenshot("live-pieces-apart");
    live.send(next());
    live.export_everywhere("pieces", next());
    live.screenshot("live-pieces-exported");
    live.close();
}

fn seconds(job: &Job) -> i64 {
    job.finished_at.unwrap() - job.started_at.unwrap()
}
