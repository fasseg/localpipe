//! Plays the demo backend against the real UI state without waiting.

use lp_core::Catalog;
use lp_core::api::{Event, UiLink, link};

use super::*;
use crate::demo::{self, Demo};
use crate::effects::{model, surface};
use crate::state::Screen;
use crate::state::workflow::Base;
use crate::state::{materials, studio};

struct Session {
    ui: Ui,
    demo: Demo,
    link: UiLink,
}

impl Session {
    /// Lets `ticks` pass and hands all events to the UI, and its answers back to the demo.
    fn run(&mut self, ticks: u32) {
        for _ in 0..=ticks / 10 {
            for _ in 0..ticks.min(10) {
                self.demo.tick();
            }
            let mut events: Vec<Event> = Vec::new();
            while let Ok(event) = self.link.events.try_recv() {
                events.push(event);
            }
            self.dispatch(Message::Backend(events));
        }
    }

    /// Hands commands to the demo and does what the app does with files.
    fn dispatch(&mut self, message: Message) {
        let mut messages = vec![message];
        while let Some(message) = messages.pop() {
            for effect in self.ui.send(message) {
                match effect {
                    Effect::Send(command) => self.demo.handle(command),
                    Effect::SaveMask(revision, snapshot) => {
                        let mask = image::DynamicImage::ImageLuma8(snapshot.image());
                        let file = self.ui.state.paths.library().join("inputs/mask.png");
                        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                        mask.save(file).unwrap();
                        let saved = Ok("inputs/mask.png".into());
                        messages.push(Message::MaskSaved(revision, saved));
                    }
                    Effect::Inspect(path) => {
                        let seen = model::inspect(&self.ui.state.absolute(&path));
                        messages.push(Message::Studio(studio::Message::Inspected(path, seen)));
                    }
                    Effect::LoadSolid(solid) => {
                        let loaded = surface::load(&solid);
                        messages
                            .push(Message::Materials(materials::Message::Loaded(solid, loaded)));
                    }
                    Effect::GuessJoints(loaded) => {
                        let guess = loaded.model.guess_joints();
                        messages
                            .push(Message::Studio(studio::Message::Guessed(loaded.path, guess)));
                    }
                    Effect::LoadModel(path) => {
                        let loaded = studio::Message::ModelLoaded(path.clone(), model::load(&path));
                        messages.push(Message::Studio(loaded));
                    }
                    _ => {}
                }
            }
        }
    }

    fn click(&mut self, text: &str) {
        for command in commands(self.ui.click(text)) {
            self.demo.handle(command);
        }
        self.run(0);
    }

    fn statuses(&self) -> Vec<JobStatus> {
        self.ui.state.jobs.iter().map(|job| job.status).collect()
    }
}

impl Session {
    /// The demo after the first run, with every model and a key for the sites.
    fn ready(folder: &std::path::Path) -> Self {
        let paths = ProjectPaths::new(folder);
        let catalog = Catalog::load(&paths.catalog_file()).unwrap();
        let (link, backend) = link();
        let demo = Demo::new(paths.clone(), catalog, backend.events);
        let mut session = Self { ui: Ui::new(), demo, link };
        session.ui.state.paths = paths;
        session.run(0);
        session.click("Install the engine");
        session.run(130);
        session.send(Message::FinishFirstRun);
        for host in ["civitai.com", "huggingface.co"] {
            session.command(Command::SetHostKey {
                host: host.into(),
                key: Some(lp_core::Secret("example-key".into())),
            });
        }
        let models: Vec<String> =
            session.ui.state.models.iter().map(|(id, _)| id.clone()).collect();
        for id in models {
            let size = session.demo.size(&id);
            session.command(Command::DownloadModel(id));
            // 60 MB in every tick.
            session.run((size / 60_000_000) as u32 + 20);
        }
        session
    }

    fn command(&mut self, command: Command) {
        self.demo.handle(command);
        self.run(0);
    }

    fn send(&mut self, message: Message) {
        self.dispatch(message);
        self.run(0);
    }
}

#[test]
fn the_demo_plays_every_new_feature() {
    use crate::state::actions::{Action, On};
    use crate::state::create::Message as Edit;
    use crate::state::workflow::Use;
    use crate::state::{addons, mask, online};
    let act = |action, job| Message::Act(On { action, job });
    let folder = demo::create_project().unwrap();
    let mut session = Session::ready(folder.path());
    assert!(session.ui.state.models.iter().all(|(_, state)| *state == ModelState::Installed));

    session.ui.write_prompt("a stone bridge");
    session.send(Message::Create(Edit::Preset(Some("photo-scene".into()))));
    session.send(Message::Generate);
    session.run(150);
    let first = session.ui.state.recent().next().unwrap().id;
    let finished = |session: &mut Session, count: usize| {
        session.run(150 * count as u32);
        // The demo runs out of memory and loses the engine once, to show what happens then.
        for _ in 0..2 {
            let jobs = session.ui.state.jobs.iter();
            let failed = jobs.filter(|job| job.status == JobStatus::Failed).map(|job| job.id);
            for job in failed.collect::<Vec<_>>() {
                session.command(Command::Retry { job, low_memory: true });
                session.run(250);
            }
        }
        let open: Vec<_> = session
            .ui
            .state
            .jobs
            .iter()
            .filter(|job| job.status != JobStatus::Succeeded)
            .map(|job| (job.id, job.status, &job.spec.workflow, &job.error))
            .collect();
        assert!(open.is_empty(), "{open:?}");
    };
    session.send(act(Action::Start(Use::Repaint), first));
    session.send(Message::Mask(mask::Message::Begin { at: (0.5, 0.5), erase: false }));
    session.send(Message::Mask(mask::Message::End));
    session.send(Message::Generate);
    finished(&mut session, 1);
    session.send(act(Action::Start(Use::Edit), first));
    session.send(Message::Generate);
    finished(&mut session, 1);
    session.send(act(Action::Upscale, first));
    finished(&mut session, 1);
    session.send(act(Action::Variations, first));
    finished(&mut session, 4);
    assert_eq!(session.ui.state.library.shown.len(), 8);

    session.send(act(Action::Favourite, first));
    assert!(session.ui.state.jobs.get(first).unwrap().favourite);
    let file = session.ui.state.output(session.ui.state.jobs.get(first).unwrap()).unwrap();
    assert!(file.is_file());
    session.send(act(Action::Delete, first));
    session.send(Message::Confirm);
    assert!(session.ui.state.jobs.get(first).is_none() && !file.exists());

    session.send(Message::FindOnline(lp_core::AddonKind::Lora));
    let search = |message| Message::Addons(addons::Message::Online(message));
    session.send(search(online::Message::Search));
    session.run(60);
    assert!(session.ui.state.addons.online.models.len() >= 12);
    let known = session.ui.state.addons.list.len();
    session.send(search(online::Message::Select(0)));
    session.send(Message::DownloadOpen);
    session.run(400);
    assert_eq!(session.ui.state.addons.list.len(), known + 1);
    let version = session.ui.state.addons.online.open().unwrap().1;
    assert!(session.ui.state.addons.is_installed(&version.sha256));
}

#[test]
fn the_demo_plays_from_setup_to_out_of_memory_and_back() {
    let folder = demo::create_project().unwrap();
    let paths = ProjectPaths::new(folder.path());
    let catalog = Catalog::load(&paths.catalog_file()).unwrap();
    let (link, backend) = link();
    let demo = Demo::new(paths.clone(), catalog, backend.events);
    let mut session = Session { ui: Ui::new(), demo, link };
    session.ui.state.paths = paths.clone();

    session.run(0);
    session.click("Install the engine");
    session.run(130);
    assert_eq!(session.ui.state.engine, EngineState::Ready);
    assert_eq!(session.ui.state.screen, Screen::FirstModels);

    session.click("Download");
    session.run(300);
    assert!(session.ui.state.is_ready(&Base::ZImage));
    session.click("Continue");

    session.ui.write_prompt("a fox");
    session.ui.send(Message::Create(crate::state::create::Message::Images(3)));
    session.click("Generate 3 images");
    assert_eq!(session.statuses(), [JobStatus::Queued; 3]);
    session.run(250);
    use JobStatus::{Failed, Succeeded};
    assert_eq!(session.statuses(), [Failed, Succeeded, Succeeded]);
    for job in session.ui.state.recent() {
        assert!(session.ui.state.output(job).unwrap().starts_with(folder.path()));
        assert!(session.ui.state.output(job).unwrap().is_file());
    }

    session.click("Retry with less memory");
    session.run(100);
    assert_eq!(session.statuses(), [Succeeded; 3]);
}

#[test]
fn the_demo_makes_a_model_from_words_to_a_game_engine() {
    use crate::state::Page;
    use crate::state::create::Message as Words;
    use crate::state::export::{self, ExportState};
    use crate::state::studio::shape::Quality;
    use crate::state::studio::{Message as Edit, Step};
    let folder = demo::create_project().unwrap();
    let mut session = Session::ready(folder.path());
    let edit = Message::Studio;
    session.send(Message::Go(Page::Studio));
    session.send(edit(Edit::Words(Words::Example("a rusty lantern"))));
    session.send(edit(Edit::Words(Words::Images(2))));
    session.send(edit(Edit::Next));
    session.run(200);
    let picture = session.ui.state.studio_batch()[0].id;
    session.send(edit(Edit::Pick(picture)));
    session.run(40);
    let studio = |session: &Session| (session.ui.state.studio.step, session.ui.state.studio.shown);
    assert_eq!(studio(&session), (Step::Model, None));

    session.send(edit(Edit::Next));
    session.run(60);
    let draft = studio(&session).1.unwrap();
    assert_eq!(session.ui.state.studio.shape.quality, Quality::Standard);
    session.send(edit(Edit::Next));
    session.run(100);
    let full = studio(&session).1.unwrap();
    assert_ne!(draft, full);

    // Making it ready for games works without the engine.
    session.command(Command::StopEngine);
    session.run(20);
    session.send(edit(Edit::Next));
    session.send(edit(Edit::Next));
    session.run(40);
    let ready = studio(&session).1.unwrap();
    assert_ne!(ready, full);
    let model = session.ui.state.stage_model().unwrap().0;
    assert_eq!((model.levels().len(), model.collision_shapes()), (3, 1));
    assert!((model.levels()[0].size[1] - 0.5).abs() < 0.01);
    assert!(model.levels()[0].triangles > model.levels()[2].triangles);

    let game = tempfile::tempdir().unwrap();
    session.send(edit(Edit::Next));
    session.send(Message::Export(export::Message::FolderPicked(game.path().into())));
    session.send(edit(Edit::Next));
    let export = session.ui.state.exports.last.as_ref().unwrap();
    assert!(matches!(&export.state, ExportState::Done { files, .. } if files[0].is_file()));
    assert_eq!(session.ui.state.settings.export_folder.as_deref(), Some(game.path()));
    session.send(edit(Edit::Next));
    assert!(session.ui.state.dialog.is_some(), "an earlier export is not replaced silently");
}

#[test]
fn the_demo_gives_a_character_a_skeleton() {
    use crate::state::Page;
    use crate::state::create::Message as Words;
    use crate::state::export::{self, ExportState};
    use crate::state::studio::prepare::Kind;
    use crate::state::studio::{Message as Edit, Step};
    use lp_core::rig::Pose;
    let folder = demo::create_project().unwrap();
    let mut session = Session::ready(folder.path());
    let edit = Message::Studio;
    session.send(Message::Go(Page::Studio));
    session.send(edit(Edit::Kind(Kind::Character)));
    session.send(edit(Edit::Words(Words::Example("a friendly blacksmith"))));
    session.send(edit(Edit::Words(Words::Images(1))));
    session.send(edit(Edit::Next));
    session.run(200);
    let picture = session.ui.state.studio_batch()[0].id;
    session.send(edit(Edit::Pick(picture)));
    session.run(40);
    // A draft, the finished model, on to the next step, and ready for games.
    session.send(edit(Edit::Next));
    session.run(60);
    session.send(edit(Edit::Next));
    session.run(100);
    session.send(edit(Edit::Next));
    session.send(edit(Edit::Next));
    session.run(40);
    session.send(edit(Edit::Next));
    assert_eq!(session.ui.state.studio.step, Step::Skeleton);
    assert!(session.ui.state.stage_joints().is_some() && session.ui.state.studio.skeleton.sure);

    session.send(edit(Edit::Next));
    session.run(40);
    let studio = &session.ui.state.studio;
    assert!(studio.rigged.is_some() && studio.shown == studio.rigged);
    let (model, is_current) = session.ui.state.stage_model().unwrap();
    assert!(is_current && model.levels().len() == 3);
    session.send(edit(Edit::Pose(Pose::Walk)));
    assert!(session.ui.state.needs_frames());

    let game = tempfile::tempdir().unwrap();
    session.send(edit(Edit::Next));
    session.send(Message::Export(export::Message::FolderPicked(game.path().into())));
    session.send(edit(Edit::Next));
    let export = session.ui.state.exports.last.as_ref().unwrap();
    assert!(matches!(&export.state, ExportState::Done { files, .. } if files[0].is_file()));
}

#[test]
fn the_demo_makes_a_material_and_building_pieces() {
    use crate::state::Page;
    use crate::state::export::{self, ExportState};
    use crate::state::materials::kit::Part;
    use crate::state::materials::{Message as Edit, Step, Tab, texture};
    let folder = demo::create_project().unwrap();
    let mut session = Session::ready(folder.path());
    let edit = Message::Materials;
    session.send(Message::Go(Page::Materials));
    session.send(edit(Edit::Texture(texture::Message::Example("old bricks"))));
    session.send(edit(Edit::Texture(texture::Message::Images(1))));
    session.send(edit(Edit::Next));
    session.run(60);
    assert_eq!(session.ui.state.materials.step, Step::Maps);
    session.send(edit(Edit::Next));
    session.run(60);
    let (model, is_current) = session.ui.state.stage_surface().unwrap();
    assert!(is_current && model.levels().len() == 3, "a ball, a block and the ground");
    session.send(edit(Edit::Next));
    session.send(edit(Edit::Next));
    session.run(30);
    let material = session.ui.state.materials.material.unwrap();
    assert_eq!(session.ui.state.jobs.get(material).unwrap().outputs.len(), 4);

    let game = tempfile::tempdir().unwrap();
    session.send(edit(Edit::Next));
    session.send(Message::Export(export::Message::FolderPicked(game.path().into())));
    session.send(edit(Edit::Next));
    let exported = |session: &Session| match session.ui.state.export_state() {
        Some(ExportState::Done { files, .. }) => files.len(),
        other => panic!("{other:?}"),
    };
    assert_eq!(exported(&session), 4);

    session.send(edit(Edit::Tab(Tab::Pieces)));
    session.send(edit(Edit::Cover(Part::Walls, Some(material))));
    session.send(edit(Edit::Next));
    session.send(edit(Edit::Next));
    session.run(40);
    let (sample, _) = session.ui.state.stage_surface().unwrap();
    assert!(sample.collision_shapes() > 10);
    session.send(edit(Edit::Apart(true)));
    session.send(edit(Edit::Next));
    session.send(edit(Edit::Next));
    assert_eq!(exported(&session), 1);
}
