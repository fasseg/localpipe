//! Everything that goes beyond making one picture from words.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::keyboard::Modifiers;
use lp_core::online::{CATALOG_HOST, OnlineCursor, OnlinePage};
use lp_core::{AddonKind, Family, OnlineModel, ParamValue, Secret};

use super::*;
use crate::mcp::remote::{Door, Status};
use crate::state::actions::{self, Action, On};
use crate::state::create::{Blocked, LoraState, Measured, Message as Edit, Shown, Source};
use crate::state::online;
use crate::state::remote_agents::Message as Remote;
use crate::state::workflow::{self, Base, Task, Use};
use crate::state::{Dialog, Menu, Page, Press, addons as files, compare, hosts, library, mask};

const CHECKPOINT: &str = "meadow-realistic.safetensors";
const WATERCOLOUR: &str = "watercolour-landscapes.safetensors";
const INK: &str = "ink-wash.safetensors";
const CLAY: &str = "clay-figures.safetensors";
const UNKNOWN: &str = "my_training_run_03.safetensors";

fn bases() -> [Base; 4] {
    [Base::ZImage, Base::Qwen, Base::Flux, Base::Checkpoint(CHECKPOINT.into())]
}

const USES: [Use; 6] = [Use::Change, Use::Repaint, Use::Edit, Use::Pose, Use::Depth, Use::Outline];

fn create(edit: Edit) -> Message {
    Message::Create(edit)
}

fn act(action: Action, job: JobId) -> Message {
    Message::Act(On { action, job })
}

fn done(id: JobId, spec: JobSpec) -> Job {
    job(id, JobStatus::Succeeded, spec)
}

/// The order that the backend promises.
fn newest_first(jobs: impl Iterator<Item = Job>) -> Vec<Job> {
    let mut jobs: Vec<Job> = jobs.collect();
    jobs.reverse();
    jobs
}

/// Three finished pictures, the newest one is wide.
fn studio() -> Ui {
    let sizes = [(1024, 1024), (880, 1168), (1360, 768)];
    let jobs = (1..).zip(sizes).map(|(id, size)| done(id, spec("a red barn", size, id)));
    let mut ui = Ui::complete(newest_first(jobs));
    ui.write_prompt("a quiet lake");
    ui
}

/// Sends a message and plays the part of the disk: measures pictures and stores masks.
fn play(ui: &mut Ui, message: Message) -> Vec<Effect> {
    let mut rest = Vec::new();
    for effect in ui.send(message) {
        let answer = match effect {
            Effect::Measure(path) => Message::Measured(path, Some((1200, 800))),
            Effect::SaveMask(revision, _) => {
                Message::MaskSaved(revision, Ok("inputs/mask.png".into()))
            }
            Effect::LoadMask(file) => {
                let white = image::GrayImage::from_pixel(1200, 800, image::Luma([255]));
                Message::MaskLoaded(file, Some(Arc::new(white)))
            }
            other => {
                rest.push(other);
                continue;
            }
        };
        rest.extend(play(ui, answer));
    }
    rest
}

fn paint(ui: &mut Ui) {
    ui.send(Message::Mask(mask::Message::Begin { at: (0.3, 0.3), erase: false }));
    ui.send(Message::Mask(mask::Message::Move((0.6, 0.6))));
    ui.send(Message::Mask(mask::Message::End));
}

fn imported(path: &str) -> Source {
    Source { path: path.into(), size: Measured::Known(1200, 800) }
}

/// The form for a task, ready to generate. `None` if another model takes over.
fn prepared(base: &Base, purpose: Option<Use>, pictures: usize) -> Option<Ui> {
    let mut ui = studio();
    ui.send(create(Edit::Model(base.clone())));
    for index in 0..pictures {
        ui.send(Message::Imported(index, Ok(imported(&format!("inputs/{index}.png")))));
    }
    if let Some(purpose) = purpose {
        ui.send(create(Edit::Use(purpose)));
        if purpose == Use::Repaint {
            paint(&mut ui);
        }
    }
    (ui.state.create.base() == *base).then_some(ui)
}

/// Every parameter has to exist in the template and have the type of the value it replaces.
fn check_contract(spec: &JobSpec) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../workflows");
    let text = std::fs::read_to_string(root.join(format!("{}.json", spec.workflow))).unwrap();
    let template: serde_json::Value = serde_json::from_str(&text).unwrap();
    let params = template["params"].as_object().unwrap();
    for (name, value) in &spec.params {
        let place = params.get(name);
        let place = place.unwrap_or_else(|| panic!("{} has no {name}", spec.workflow));
        let [node, input] = [0, 1].map(|index| place[index].as_str().unwrap());
        let default = &template["graph"][node]["inputs"][input];
        let fits = match value {
            ParamValue::Int(_) => default.is_i64() || default.is_u64(),
            ParamValue::Float(_) => default.is_number(),
            ParamValue::Text(_) => default.is_string(),
            _ => false,
        };
        assert!(fits, "{}: {name} = {value:?} replaces {default}", spec.workflow);
    }
    // What a template may keep. All others would silently make another picture than asked for.
    let optional: &[&str] = match spec.workflow.as_str() {
        "inpaint" => &["unet", "strength", "control"],
        "upscale" => &["unet", "strength", "steps"],
        _ => &["unet", "control_end"],
    };
    for name in params.keys().filter(|name| !optional.contains(&name.as_str())) {
        assert!(spec.params.contains_key(name), "{} needs {name}", spec.workflow);
    }
    if !spec.loras.is_empty() {
        assert!(!template["lora_slot"].is_null(), "{} takes no LoRAs", spec.workflow);
    }
}

fn number(spec: &JobSpec, name: &str) -> f64 {
    match spec.params[name] {
        ParamValue::Int(value) => value as f64,
        ParamValue::Float(value) => value,
        _ => panic!("{name} is not a number"),
    }
}

#[test]
fn every_task_fills_its_template() {
    let mut used = std::collections::BTreeSet::new();
    let mut check = |ui: &mut Ui| {
        let specs = enqueued(play(ui, Message::Generate));
        assert_eq!(specs.len(), 1);
        check_contract(&specs[0]);
        used.insert(specs[0].workflow.clone());
        let grid = f64::from(ui.state.create.base().grid());
        for side in ["width", "height"] {
            assert_eq!(number(&specs[0], side) % grid, 0.0, "{}", specs[0].workflow);
        }
    };
    for base in bases() {
        check(&mut prepared(&base, None, 0).unwrap());
        for purpose in USES {
            let most = if purpose == Use::Edit { 3 } else { 1 };
            for pictures in 1..=most {
                let ui = prepared(&base, Some(purpose), pictures);
                assert_eq!(ui.is_some(), base.supports(purpose), "{base:?} {purpose:?}");
                ui.map(|mut ui| check(&mut ui));
            }
        }
    }
    let ui = studio();
    let upscale = actions::upscale(ui.state.jobs.get(1).unwrap()).unwrap();
    check_contract(&upscale);
    used.insert(upscale.workflow);
    let known: std::collections::BTreeSet<_> =
        workflow::Templates::names().map(str::to_owned).collect();
    assert_eq!(used, known);
}

#[test]
fn reuse_repeats_every_kind_of_job() {
    for base in bases() {
        for purpose in std::iter::once(None).chain(USES.map(Some)) {
            let pictures = match purpose {
                None => 0,
                Some(Use::Edit) => 2,
                Some(_) => 1,
            };
            let Some(mut ui) = prepared(&base, purpose, pictures) else { continue };
            for edit in [
                Edit::Strength(0.35),
                Edit::Control(0.55),
                Edit::Size(1168, 880),
                Edit::Steps(12),
                Edit::FluxSteps(24),
                Edit::SdxlSteps(35),
                Edit::Cfg(7.5),
                Edit::Sampler("euler".into()),
                Edit::Negative("fog, rain".into()),
                Edit::Preset(Some("photo-scene".into())),
                Edit::AddLora(WATERCOLOUR.into()),
                Edit::AddLora(CLAY.into()),
                Edit::AddLora(INK.into()),
            ] {
                ui.send(create(edit));
            }
            let spec = enqueued(play(&mut ui, Message::Generate)).remove(0);
            check_contract(&spec);
            assert_eq!(spec.written_prompt.as_deref(), Some("a quiet lake"));

            let mut other = Ui::complete(vec![done(9, spec.clone())]);
            play(&mut other, act(Action::Reuse, 9));
            assert_eq!(other.state.create.prompt_text(), "a quiet lake");
            let again = enqueued(play(&mut other, Message::Generate));
            assert_eq!(again, [spec], "{base:?} {purpose:?}");
        }
    }
}

#[test]
fn reusing_an_enlarged_picture_gives_the_settings_it_was_made_with() {
    let mut ui = studio();
    let upscale = actions::upscale(ui.state.jobs.get(2).unwrap()).unwrap();
    ui.event(Event::Job(done(4, upscale)));
    ui.send(act(Action::Reuse, 4));
    let form = &ui.state.create;
    assert!(form.sources.is_empty());
    assert_eq!((form.size, form.seed.as_str()), ((880, 1168), "2"));
}

#[test]
fn the_amount_of_change_is_spread_over_the_slider() {
    let strength = |base: &Base, slider: Option<f64>| {
        let mut ui = prepared(base, Some(Use::Change), 1).unwrap();
        slider.map(|value| ui.send(create(Edit::Strength(value))));
        number(&enqueued(play(&mut ui, Message::Generate))[0], "strength")
    };
    assert_eq!(strength(&Base::ZImage, None), 0.84);
    assert_eq!(strength(&Base::ZImage, Some(0.1)), 0.19);
    assert_eq!(strength(&Base::ZImage, Some(1.0)), 1.0);
    let checkpoint = Base::Checkpoint(CHECKPOINT.into());
    assert_eq!(strength(&checkpoint, None), 0.6);
    assert_eq!(strength(&checkpoint, Some(0.35)), 0.35);
}

#[test]
fn a_task_that_the_model_cannot_do_switches_the_model_visibly() {
    let mut ui = studio();
    ui.send(act(Action::Start(Use::Edit), 3));
    assert_eq!(ui.state.create.base(), Base::Flux);
    assert!(ui.shows("Used because Z-Image-Turbo cannot edit with words."));
    ui.send(create(Edit::Use(Use::Change)));
    assert_eq!(ui.state.create.base(), Base::ZImage, "the choice comes back");

    ui.send(create(Edit::Model(Base::Flux)));
    assert_eq!(ui.state.create.purpose, Use::Edit, "the only thing it does with a picture");
    ui.send(create(Edit::Use(Use::Pose)));
    assert_eq!(ui.state.create.base(), Base::ZImage);
}

#[test]
fn editing_takes_the_model_that_is_installed() {
    let mut ui = Ui::ready(vec![done(1, spec("a barn", (1024, 1024), 1))]);
    ui.send(act(Action::Start(Use::Edit), 1));
    assert_eq!(ui.state.create.base(), Base::Qwen, "everyone can download it");
    // FLUX is faster, so it is used as soon as it is there.
    for (workflow, base) in [("edit_image_1", Base::Qwen), ("edit_image_flux_1", Base::Flux)] {
        for id in ui.state.templates.models(workflow).to_vec() {
            ui.event(Event::Model { id, state: ModelState::Installed });
        }
        assert_eq!(ui.state.create.base(), base);
    }
}

#[test]
fn the_size_follows_the_picture_until_the_user_chooses_one() {
    let mut ui = studio();
    ui.send(act(Action::Start(Use::Change), 3));
    assert_eq!(ui.state.create.output_size(), (1360, 768));
    ui.send(create(Edit::Size(1024, 1024)));
    assert_eq!(ui.state.create.output_size(), (1024, 1024));
    ui.send(create(Edit::SizeOfPicture));
    ui.send(create(Edit::Model(Base::Qwen)));
    let (width, height) = ui.state.create.output_size();
    assert_eq!((width % 32, height % 32), (0, 0));
}

#[test]
fn pictures_can_be_added_replaced_and_removed() {
    let mut ui = studio();
    let effects = ui.send(Message::Import(0, "/tmp/photo.jpg".into()));
    assert_eq!(effects, [Effect::Import(0, "/tmp/photo.jpg".into())]);
    ui.send(Message::Imported(0, Err("This is not a picture.".into())));
    assert!(ui.shows("This is not a picture."));
    assert!(ui.state.create.sources.is_empty());

    ui.send(Message::OpenMenu(Menu::Picture(0)));
    ui.send(Message::PicturePath("file:///tmp/a b.png".into()));
    let effects = ui.send(Message::ImportPath(0));
    assert_eq!(effects, [Effect::Import(0, "/tmp/a b.png".into())]);
    ui.send(Message::Imported(0, Ok(imported("inputs/a.png"))));
    ui.send(create(Edit::Use(Use::Edit)));
    let effects = ui.send(Message::Dropped("/tmp/second.png".into()));
    assert!(effects.contains(&Effect::Import(1, "/tmp/second.png".into())));
    ui.send(Message::Imported(1, Ok(imported("inputs/b.png"))));
    ui.send(Message::TakeResult(2, 1));
    let paths = |ui: &Ui| -> Vec<String> {
        ui.state.create.sources.iter().map(|source| source.path.clone()).collect()
    };
    assert_eq!(paths(&ui), ["inputs/a.png", "inputs/b.png", "images/1.png"]);
    ui.send(create(Edit::RemovePicture(0)));
    assert_eq!(paths(&ui), ["inputs/b.png", "images/1.png"]);
    assert_eq!(ui.state.create.workflow(), "edit_image_flux_2");
}

#[test]
fn repainting_needs_an_area_and_saves_it_once() {
    let mut ui = studio();
    ui.send(act(Action::Start(Use::Repaint), 3));
    assert_eq!(ui.state.create.shown, Shown::Mask);
    assert_eq!(ui.state.specs(), Err(Blocked::EmptyMask));
    assert!(ui.shows("Paint over the area that should change"));

    paint(&mut ui);
    let effects = ui.send(Message::Generate);
    let [Effect::SaveMask(revision, _)] = effects[..] else { panic!("{effects:?}") };
    assert!(ui.send(Message::Generate).is_empty(), "it is being saved already");
    let saved = Message::MaskSaved(revision, Ok("inputs/mask.png".into()));
    let specs = enqueued(ui.send(saved));
    assert_eq!(specs[0].params["mask"], ParamValue::Text("inputs/mask.png".into()));
    assert_eq!(enqueued(ui.send(Message::Generate)).len(), 1, "the same area is not saved again");

    ui.send(create(Edit::Show(Shown::Mask)));
    ui.send(Message::Press(Press::Undo));
    assert_eq!(ui.state.specs(), Err(Blocked::EmptyMask));
    ui.send(Message::Press(Press::Redo));
    assert!(ui.state.specs().is_ok());
}

#[test]
fn a_mask_that_cannot_be_saved_is_explained() {
    let mut ui = prepared(&Base::ZImage, Some(Use::Repaint), 1).unwrap();
    let effects = ui.send(Message::Generate);
    let [Effect::SaveMask(revision, _)] = effects[..] else { panic!("{effects:?}") };
    let failed = Message::MaskSaved(revision, Err("The disk is full.".into()));
    assert!(enqueued(ui.send(failed)).is_empty());
    assert!(ui.shows("The disk is full."));
    assert!(matches!(ui.send(Message::Generate)[..], [Effect::SaveMask(..)]), "try again");
}

#[test]
fn only_fitting_loras_are_sent() {
    let mut ui = studio();
    for file in [WATERCOLOUR, INK, CLAY, UNKNOWN, "deleted.safetensors"] {
        ui.send(create(Edit::AddLora(file.into())));
        ui.send(create(Edit::AddLora(file.into())));
    }
    assert_eq!(ui.state.create.loras.len(), 5, "each one only once");
    let sent = |ui: &mut Ui| -> Vec<(String, f32)> {
        let specs = enqueued(play(ui, Message::Generate));
        specs[0].loras.iter().map(|lora| (lora.file.clone(), lora.strength)).collect()
    };
    assert_eq!(sent(&mut ui), [(WATERCOLOUR.to_owned(), 0.8)]);
    assert!(ui.shows("Not used: made for Pony, not for Z-Image-Turbo."));

    let known = ui.state.known();
    let state = |file, base: &Base| known.lora_state(file, base);
    let checkpoint = Base::Checkpoint(CHECKPOINT.into());
    assert_eq!(state(WATERCOLOUR, &Base::ZImage), LoraState::Fits);
    assert_eq!(state(INK, &checkpoint), LoraState::Partly(Family::Pony));
    assert_eq!(state(UNKNOWN, &checkpoint), LoraState::UnknownFamily);
    assert_eq!(state("deleted.safetensors", &checkpoint), LoraState::NotInstalled);

    ui.send(create(Edit::Model(checkpoint)));
    ui.send(create(Edit::LoraStrength(1, -999)));
    assert_eq!(sent(&mut ui), [(INK.to_owned(), -1.0)]);
    ui.send(create(Edit::ToggleLora(1)));
    assert!(sent(&mut ui).is_empty());
    ui.send(create(Edit::RemoveLora(1)));
    assert!(ui.state.create.loras.iter().all(|row| row.file != INK));
}

#[test]
fn trigger_words_are_added_to_the_prompt() {
    let mut ui = studio();
    ui.send(create(Edit::AddLora(WATERCOLOUR.into())));
    ui.send(create(Edit::Insert("soft paper texture".into())));
    assert_eq!(ui.state.create.prompt_text(), "a quiet lake, soft paper texture");
}

#[test]
fn a_preset_changes_text_and_size() {
    let mut ui = studio();
    ui.send(create(Edit::Preset(Some("photo-scene".into()))));
    let spec = enqueued(ui.send(Message::Generate)).remove(0);
    let ParamValue::Text(full) = &spec.params["prompt"] else { panic!() };
    assert!(full.contains("a quiet lake") && full.len() > 30);
    assert_eq!(spec.written_prompt.as_deref(), Some("a quiet lake"));
    assert_eq!(spec.preset.as_deref(), Some("photo-scene"));
    assert_eq!((number(&spec, "width"), number(&spec, "height")), (1344.0, 768.0));
    ui.send(create(Edit::ToggleFullText));
    assert!(ui.shows(full));

    // SDXL also gets what the preset wants to avoid.
    ui.send(create(Edit::Model(Base::Checkpoint(CHECKPOINT.into()))));
    ui.send(create(Edit::Negative("fog".into())));
    let spec = enqueued(ui.send(Message::Generate)).remove(0);
    let ParamValue::Text(negative) = &spec.params["negative"] else { panic!() };
    assert!(negative.starts_with("fog, "));
}

/// Otherwise a new prompt seems to have no effect, because the old settings are still at work.
#[test]
fn what_is_used_besides_the_prompt_is_shown_and_can_be_cleared() {
    let mut ui = studio();
    assert_eq!(ui.state.create.extras(ui.state.known()), Vec::<String>::new());
    assert!(!ui.shows("Clear"));

    ui.send(create(Edit::Preset(Some("character-sheet".into()))));
    ui.send(create(Edit::AddLora(WATERCOLOUR.into())));
    ui.send(create(Edit::Seed("42".into())));
    let with_picture = act(Action::Start(Use::Change), 1);
    ui.send(with_picture);
    let expected = ["preset Character for 3D", "1 picture", "1 LoRA", "fixed seed"];
    assert_eq!(ui.state.create.extras(ui.state.known()), expected);
    assert!(ui.shows("Also used: preset Character for 3D, 1 picture, 1 LoRA, fixed seed"));

    ui.write_prompt("a woman");
    ui.click("Clear");
    assert!(ui.state.create.extras(ui.state.known()).is_empty());
    let spec = enqueued(ui.send(Message::Generate)).remove(0);
    assert_eq!(
        (spec.workflow.as_str(), spec.preset, spec.written_prompt),
        ("text_to_image", None, None)
    );
    assert_eq!(spec.params["prompt"], ParamValue::Text("a woman".into()));
    assert_ne!(spec.params["seed"], ParamValue::Int(42));
    assert!(spec.loras.is_empty());
    assert_eq!(ui.state.create.loras.len(), 1, "it is switched off, but still in the list");
}

#[test]
fn a_broken_preset_file_only_costs_the_presets() {
    let good = Ui::new().state;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("presets.toml");
    std::fs::write(&file, "[[preset]\nid = ").unwrap();
    let broken = Preset::load_all(&file);
    let (paths, catalog, templates) = (good.paths, good.catalog, good.templates);
    let mut ui = Ui { state: State::new(paths, catalog, templates, broken), folder: None };
    let snapshot = snapshot(EngineState::Ready, vec![], vec![], vec![]);
    ui.event(Event::Snapshot(Box::new(snapshot)));
    assert!(ui.shows("Presets are not available until presets.toml is repaired."));
    let toast = ui.state.toasts[0].id;
    ui.send(Message::CloseToast(toast));
    assert!(!ui.shows("Preset"), "no button without presets");
}

#[test]
fn variations_and_upscaling_keep_what_matters() {
    let mut ui = studio();
    let specs = enqueued(ui.send(act(Action::Variations, 3)));
    let seeds: std::collections::HashSet<i64> =
        specs.iter().map(|spec| number(spec, "seed") as i64).collect();
    assert_eq!((specs.len(), seeds.len()), (4, 4));
    for spec in &specs {
        check_contract(spec);
        assert_eq!(number(spec, "strength"), 0.86);
        assert_eq!(spec.params["image"], ParamValue::Text("images/3.png".into()));
        assert_eq!(spec.params["prompt"], ParamValue::Text("a red barn".into()));
    }

    let upscale = enqueued(ui.send(act(Action::Upscale, 1))).remove(0);
    assert_eq!((number(&upscale, "width"), number(&upscale, "height")), (2048.0, 2048.0));
    ui.event(Event::Job(done(4, upscale)));
    assert!(actions::upscale(ui.state.jobs.get(4).unwrap()).is_none(), "large enough");
    assert!(ui.send(act(Action::Upscale, 4)).is_empty());

    // A checkpoint varies its own pictures and keeps its settings.
    ui.send(create(Edit::Model(Base::Checkpoint(CHECKPOINT.into()))));
    ui.send(create(Edit::Cfg(8.0)));
    let made = enqueued(ui.send(Message::Generate)).remove(0);
    ui.event(Event::Job(done(5, made)));
    let spec = enqueued(ui.send(act(Action::Variations, 5))).remove(0);
    check_contract(&spec);
    assert_eq!((number(&spec, "strength"), number(&spec, "cfg")), (0.6, 8.0));

    // The other models cannot change a whole picture, so Z-Image does it.
    for base in [Base::Qwen, Base::Flux] {
        ui.send(create(Edit::Model(base)));
        let made = enqueued(ui.send(Message::Generate)).remove(0);
        ui.event(Event::Job(done(6, made)));
        let spec = enqueued(ui.send(act(Action::Variations, 6))).remove(0);
        check_contract(&spec);
        assert_eq!(spec.workflow, "image_to_image");
    }
}

#[test]
fn an_action_that_needs_a_download_offers_it() {
    let mut ui = Ui::ready(vec![done(1, spec("a barn", (1024, 1024), 1))]);
    assert!(enqueued(ui.send(act(Action::Upscale, 1))).is_empty());
    assert_eq!(ui.state.dialog, Some(Dialog::NeedsModels("upscale")));
    let downloads = commands(ui.send(Message::Confirm));
    assert!(matches!(&downloads[..], [Command::DownloadModel(_)]), "{downloads:?}");
}

#[test]
fn a_model_with_a_login_leads_to_its_page_and_the_key() {
    let mut ui = Ui::ready(vec![]);
    ui.write_prompt("a barn");
    ui.send(create(Edit::Model(Base::Flux)));
    assert!(matches!(ui.state.specs(), Err(Blocked::ModelMissing(_))));
    assert!(!ui.shows("Download model"), "it would be refused");
    let effects = ui.click("Open page");
    let [Effect::OpenPage(page)] = &effects[..] else { panic!("{effects:?}") };
    assert!(page.starts_with("https://huggingface.co/"));

    ui.click("Enter key");
    assert_eq!(ui.state.page, Page::Settings);
    assert_eq!(ui.state.hosts.editing.as_deref(), Some(CATALOG_HOST));
    ui.send(Message::Hosts(hosts::Message::Key(Secret("hf_example".into()))));
    let sent = commands(ui.click("Save"));
    let key = Some(Secret("hf_example".into()));
    assert_eq!(sent, [Command::SetHostKey { host: CATALOG_HOST.into(), key }]);
    assert_eq!(ui.state.page, Page::Create, "back to where the key was missing");

    let mut list = shop::hosts();
    list.iter_mut().find(|host| host.host == CATALOG_HOST).unwrap().has_key = true;
    ui.event(Event::Hosts(list));
    let sent = commands(ui.send(Message::DownloadMissing));
    let Some(Command::DownloadModel(id)) = sent.first() else { panic!("{sent:?}") };
    let (id, message) = (id.clone(), "The site refused the download.".into());
    ui.event(Event::Model { id, state: ModelState::Failed { message } });
    assert!(ui.shows("check that you have accepted the licence"));
    assert!(ui.shows("Change key"));
}

#[test]
fn compare_starts_with_the_picture_it_was_made_from() {
    let mut ui = studio();
    let change = actions::variations(ui.state.jobs.get(1).unwrap()).remove(0);
    ui.event(Event::Job(done(4, change)));
    ui.send(act(Action::Compare, 4));
    let paths = |ui: &Ui| {
        let compare = ui.state.compare.as_ref().unwrap();
        (compare.before.path.clone(), compare.after.path.clone())
    };
    assert_eq!(paths(&ui), ("images/1.png".into(), "images/4.png".into()));
    ui.click("Side by side");
    assert_eq!(ui.state.compare.as_ref().unwrap().layout, compare::Layout::SideBySide);
    ui.send(Message::Compare(compare::Message::Swap));
    assert_eq!(paths(&ui), ("images/4.png".into(), "images/1.png".into()));
    ui.send(Message::Press(Press::Left));
    assert!((ui.state.compare.as_ref().unwrap().divider - 0.45).abs() < 1e-6);
    ui.send(Message::Escape);
    assert!(ui.state.compare.is_none());

    // Without a source: the one before it.
    ui.send(act(Action::Compare, 3));
    assert_eq!(paths(&ui), ("images/2.png".into(), "images/3.png".into()));
}

fn archive() -> Ui {
    let prompt = ["a red barn", "Old Mill at dusk"];
    let jobs = (1..=40).map(|id| {
        let mut job = done(id, spec(prompt[id as usize % 2], (1024, 1024), id));
        job.favourite = id % 4 == 0;
        job.in_queue = id > 38;
        job
    });
    let mut ui = Ui::complete(newest_first(jobs));
    ui.send(Message::Go(Page::Library));
    ui
}

fn in_library(ui: &mut Ui, message: library::Message) {
    ui.send(Message::Library(message));
}

#[test]
fn the_library_filters_by_words_model_and_favourites() {
    let mut ui = archive();
    assert_eq!(ui.state.library.shown.len(), 40, "also those that left the queue");
    assert_eq!(ui.state.library.shown[0], 40, "newest first");
    in_library(&mut ui, library::Message::Search("mill OLD".into()));
    assert_eq!(ui.state.library.shown.len(), 20);
    in_library(&mut ui, library::Message::Favourites);
    assert!(ui.state.library.shown.is_empty());
    assert!(ui.shows("Nothing found"));
    in_library(&mut ui, library::Message::Search("barn".into()));
    assert_eq!(ui.state.library.shown.len(), 10);
    in_library(&mut ui, library::Message::Model(Some(Base::Qwen)));
    assert!(ui.state.library.shown.is_empty());
    in_library(&mut ui, library::Message::ClearFilters);
    assert_eq!(ui.state.library.shown.len(), 40);
}

#[test]
fn several_pictures_are_selected_and_deleted_after_a_question() {
    let mut ui = archive();
    in_library(&mut ui, library::Message::Click(40));
    ui.send(Message::Modifiers(Modifiers::SHIFT));
    in_library(&mut ui, library::Message::Click(37));
    ui.send(Message::Modifiers(Modifiers::CTRL));
    in_library(&mut ui, library::Message::Click(38));
    in_library(&mut ui, library::Message::Click(10));
    ui.send(Message::Modifiers(Modifiers::empty()));
    assert_eq!(ui.state.library.selected, [40, 39, 37, 10]);
    let changed = commands(ui.send(Message::FavouriteSelected(true)));
    assert_eq!(changed.len(), 3, "40 is one already");

    assert!(commands(ui.send(Message::Press(Press::Delete))).is_empty());
    assert!(ui.shows("Delete 4 images?"));
    assert!(ui.shows("deleted from your disk for good"));
    let sent = commands(ui.click("Delete for good"));
    assert_eq!(sent, [Command::DeleteResults(vec![40, 39, 37, 10])]);
    for id in [40, 39, 37] {
        ui.event(Event::JobRemoved(id));
    }
    assert_eq!(ui.state.library.selected, [10]);
    assert_eq!(ui.state.library.shown.len(), 37);

    // Something that a filter hides must not stay selected and be deleted by accident.
    in_library(&mut ui, library::Message::Search("mill".into()));
    assert!(ui.state.library.selected.is_empty());
    ui.send(Message::Press(Press::SelectAll));
    assert_eq!(ui.state.library.selected.len(), ui.state.library.shown.len());
}

#[test]
fn the_library_walks_with_the_keyboard_and_finds_sources() {
    let mut ui = archive();
    for press in [Press::Right, Press::Right, Press::Left, Press::Right] {
        ui.send(Message::Press(press));
    }
    assert_eq!(ui.state.library.selected, [39]);
    in_library(&mut ui, library::Message::Favourites);
    let effects = ui.send(Message::Locate(3));
    assert_eq!(ui.state.library.selected, [3]);
    assert!(!ui.state.library.favourites, "the filter would hide it");
    let scrolled = |effect: &Effect| matches!(effect, Effect::ScrollTo(_, offset) if *offset > 0.0);
    assert!(effects.iter().any(scrolled));
}

#[test]
fn a_large_library_only_loads_what_is_visible() {
    let jobs = (1..=3_000).map(|id| done(id, spec("a barn", (1024, 1024), id)));
    let mut ui = Ui::complete(jobs.collect());
    ui.state.page = Page::Library;
    let scroll = Message::Library(library::Message::Scrolled(40_000.0));
    let effects = ui.state.update(scroll);
    let loads = effects.iter().filter(|effect| matches!(effect, Effect::LoadImage(_))).count();
    assert!((1..100).contains(&loads), "{loads}");
}

fn installed(kind: AddonKind, file: &str) -> files::Id {
    files::Id { kind, file: file.into() }
}

fn in_addons(ui: &mut Ui, message: files::Message) -> Vec<Effect> {
    ui.send(Message::Addons(message))
}

#[test]
fn addons_are_edited_and_deleted_after_a_question() {
    let mut ui = studio();
    ui.send(Message::Go(Page::Addons));
    let id = installed(AddonKind::Lora, WATERCOLOUR);
    in_addons(&mut ui, files::Message::Select(Some(id.clone())));
    in_addons(&mut ui, files::Message::Name("Wet paper".into()));
    in_addons(&mut ui, files::Message::Words(" wash,, ink ".into()));
    in_addons(&mut ui, files::Message::Strength(65));
    let scanned = ui.state.addons.open().unwrap().clone();
    ui.event(Event::Addon(scanned));
    let sent = commands(ui.click("Save"));
    let [Command::UpdateAddon(changed)] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!((changed.name.as_str(), changed.strength), ("Wet paper", 0.65));
    assert_eq!(changed.trigger_words, ["wash", "ink"]);

    assert!(commands(ui.send(Message::Open(Dialog::DeleteAddon(id.clone())))).is_empty());
    let sent = commands(ui.send(Message::Confirm));
    assert_eq!(sent, [Command::DeleteAddon { kind: id.kind, file: id.file.clone() }]);
    ui.event(Event::AddonRemoved { kind: id.kind, file: id.file });
    assert!(ui.state.addons.open().is_none());
}

#[test]
fn an_unknown_family_is_asked_for() {
    let mut ui = studio();
    ui.send(Message::Go(Page::Addons));
    in_addons(&mut ui, files::Message::Select(Some(installed(AddonKind::Lora, UNKNOWN))));
    assert!(ui.shows("Which model is it made for?"));
    let sent = commands(ui.click("Illustrious"));
    let [Command::UpdateAddon(changed)] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!(changed.family, Some(Family::Illustrious));
}

#[test]
fn a_running_import_is_shown_until_it_ends() {
    let mut ui = studio();
    ui.send(Message::Go(Page::Addons));
    let source = PathBuf::from("/tmp/new.safetensors");
    let sent = commands(ui.send(Message::Dropped(source.clone())));
    assert_eq!(sent, [Command::ImportAddon { kind: AddonKind::Lora, source: source.clone() }]);
    assert!(ui.shows("new.safetensors"));
    let addon = lp_core::Addon { file: "new.safetensors".into(), ..addons().remove(1) };
    ui.event(Event::Addon(addon));
    assert!(ui.state.addons.importing.is_empty());

    ui.send(Message::ImportAddon(AddonKind::Lora, source));
    let text = "This file is installed already.".to_owned();
    ui.event(Event::Notice(lp_core::api::Notice { level: lp_core::api::NoticeLevel::Info, text }));
    assert!(ui.state.addons.importing.is_empty());
}

fn in_search(ui: &mut Ui, message: online::Message) -> Vec<Command> {
    commands(in_addons(ui, files::Message::Online(message)))
}

fn models(range: std::ops::Range<usize>) -> Vec<OnlineModel> {
    range.map(|index| shop::invented(index, AddonKind::Lora, &Family::ZImage)).collect()
}

fn page(models: Vec<OnlineModel>, more: bool) -> OnlinePage {
    let next = more.then(|| OnlineCursor([("civitai.com".to_owned(), "x".to_owned())].into()));
    OnlinePage { models, next, hidden: 1, problems: vec![] }
}

fn answer(ui: &mut Ui, page: OnlinePage) -> Vec<Command> {
    let request = ui.state.addons.online.request;
    commands(ui.event(Event::Online { request, result: Ok(page) }))
}

#[test]
fn nothing_is_searched_before_the_user_asks() {
    let mut ui = studio();
    assert!(commands(ui.send(Message::FindOnline(AddonKind::Lora))).is_empty());
    for change in [
        online::Message::Text("barn".into()),
        online::Message::Sort(lp_core::online::OnlineSort::Newest),
        online::Message::Kind(AddonKind::Checkpoint),
        online::Message::Kind(AddonKind::Lora),
    ] {
        assert!(in_search(&mut ui, change).is_empty());
    }
    let sent = in_search(&mut ui, online::Message::Search);
    let [Command::SearchOnline { query, cursor: None, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!((query.text.as_str(), &query.families[..]), ("barn", &[Family::ZImage][..]));
    // From now on a filter repeats the search.
    let sent = in_search(&mut ui, online::Message::Families(online::Families::AnySdxl));
    let [Command::SearchOnline { query, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!(query.families, [Family::Sdxl, Family::Pony, Family::Illustrious]);
}

#[test]
fn answers_to_older_searches_are_ignored() {
    let mut ui = studio();
    ui.send(Message::FindOnline(AddonKind::Lora));
    in_search(&mut ui, online::Message::Search);
    let old = ui.state.addons.online.request;
    in_search(&mut ui, online::Message::Search);
    ui.event(Event::Online { request: old, result: Ok(page(models(0..5), false)) });
    ui.event(Event::Online { request: old, result: Err("too late".into()) });
    assert_eq!(ui.state.addons.online.status, online::Status::Searching);
    assert!(ui.state.addons.online.models.is_empty());
    answer(&mut ui, page(models(5..8), false));
    assert_eq!(ui.state.addons.online.models.len(), 3);
}

#[test]
fn pages_are_loaded_until_the_screen_is_full_but_never_endlessly() {
    let mut ui = studio();
    ui.send(Message::FindOnline(AddonKind::Lora));
    in_search(&mut ui, online::Message::Search);
    let mut pages = 1;
    // Every page repeats a model of the one before it.
    while !answer(&mut ui, page(models(pages..pages + 2), true)).is_empty() {
        pages += 1;
    }
    assert_eq!(pages, 4);
    let online = &ui.state.addons.online;
    assert_eq!((online.models.len(), online.hidden), (5, 4));
    assert!(ui.shows("Load more"));
    assert_eq!(in_search(&mut ui, online::Message::More).len(), 1);
    assert!(in_search(&mut ui, online::Message::More).is_empty(), "one at a time");
    assert!(answer(&mut ui, page(models(100..140), true)).is_empty(), "enough");
    assert_eq!(ui.state.addons.online.models.len(), 45);
}

#[test]
fn text_from_strangers_is_bounded() {
    let mut ui = studio();
    ui.send(Message::FindOnline(AddonKind::Lora));
    in_search(&mut ui, online::Message::Search);
    let mut model = models(0..1).remove(0);
    model.name = "n\u{202e}\n".repeat(5_000);
    model.description = "d".repeat(1_000_000);
    model.versions[0].trigger_words = vec!["w".repeat(9_000); 900];
    model.versions[0].name.clear();
    let empty = OnlineModel { versions: vec![], id: 7, ..model.clone() };
    answer(&mut ui, page(vec![model, empty], false));
    let shown = &ui.state.addons.online.models;
    assert_eq!(shown.len(), 1, "without a version there is nothing to get");
    assert!(shown[0].name.chars().count() <= 121 && !shown[0].name.contains(['\n', '\u{202e}']));
    assert!(shown[0].description.chars().count() <= 1_201);
    assert!(shown[0].versions[0].trigger_words.len() <= 40);
    in_search(&mut ui, online::Message::Select(0));
    assert!(ui.shows("Download"));
}

/// The search page with the detail panel of one result.
fn offered(index: usize) -> (Ui, lp_core::AddonSource) {
    let mut ui = studio();
    ui.send(Message::FindOnline(AddonKind::Lora));
    in_search(&mut ui, online::Message::Search);
    answer(&mut ui, page(models(index..index + 1), false));
    in_search(&mut ui, online::Message::Select(0));
    let (model, version) = ui.state.addons.online.open().unwrap();
    let source = model.source(version);
    (ui, source)
}

fn with_key(host: &str) -> Event {
    let mut list = shop::hosts();
    list.iter_mut().find(|known| known.host == host).unwrap().has_key = true;
    Event::Hosts(list)
}

#[test]
fn a_download_can_be_paused_refused_and_finished() {
    let (mut ui, source) = offered(0);
    let state = |ui: &mut Ui, state| {
        ui.event(Event::AddonDownload { source: source.clone(), state });
    };
    assert!(matches!(commands(ui.click("Download"))[..], [Command::DownloadAddon { .. }]));
    state(&mut ui, ModelState::Downloading { done: 1, total: 4, bytes_per_second: 1 });
    assert_eq!(commands(ui.click("Pause")), [Command::PauseAddon(source.clone())]);
    state(&mut ui, ModelState::Paused { done: 1, total: 4 });
    assert!(matches!(commands(ui.click("Resume"))[..], [Command::DownloadAddon { .. }]));

    let message = "civitai.com asks for an account. Add an API key for it in Settings.".into();
    state(&mut ui, ModelState::Failed { message });
    ui.click("Enter key");
    assert_eq!(
        (ui.state.page, ui.state.hosts.editing.as_deref()),
        (Page::Settings, Some("civitai.com"))
    );
    ui.send(Message::Hosts(hosts::Message::Key(Secret("example-key".into()))));
    ui.click("Save");
    ui.event(with_key("civitai.com"));
    assert_eq!(ui.state.page, Page::Addons);
    assert!(matches!(commands(ui.click("Try again"))[..], [Command::DownloadAddon { .. }]));

    let sha256 = ui.state.addons.online.open().unwrap().1.sha256.clone();
    let addon =
        lp_core::Addon { sha256: Some(sha256), file: "x.safetensors".into(), ..addons().remove(1) };
    ui.event(Event::Addon(addon));
    state(&mut ui, ModelState::Installed);
    assert!(!ui.shows("Try again"));
    assert!(ui.send(Message::Escape).is_empty());
    assert!(ui.state.addons.online.selected.is_none());
    assert!(ui.shows("Installed"));
}

#[test]
fn a_paid_file_is_explained() {
    let (mut ui, _) = offered(6);
    assert!(ui.state.addons.online.open().unwrap().1.paid);
    assert!(ui.shows("This version has to be paid for on its page."));
    assert!(commands(ui.send(Message::DownloadOpen)).is_empty());
    let effects = ui.click("Open page");
    assert!(matches!(&effects[..], [Effect::OpenPage(url)] if url.starts_with("https://")));
    ui.event(with_key("civitai.com"));
    assert!(matches!(commands(ui.click("Download"))[..], [Command::DownloadAddon { .. }]));
}

#[test]
fn a_pasted_link_opens_its_model() {
    let mut ui = studio();
    ui.send(Message::FindOnline(AddonKind::Lora));
    assert!(in_search(&mut ui, online::Message::OpenLink).is_empty());
    let link = "https://civitai.com/models/123";
    in_search(&mut ui, online::Message::Link(format!(" {link} ")));
    let sent = in_search(&mut ui, online::Message::OpenLink);
    assert!(matches!(&sent[..], [Command::OpenLink { link: sent, .. }] if sent == link));
    answer(&mut ui, page(models(2..3), false));
    assert!(ui.state.addons.online.open().is_some());
}

#[test]
fn a_key_leaves_the_state_when_it_is_sent() {
    let mut ui = Ui::ready(vec![]);
    ui.send(Message::Go(Page::Settings));
    let change = |ui: &mut Ui, message| commands(ui.send(Message::Hosts(message)));
    change(&mut ui, hosts::Message::EditKey(Some("civitai.com".into())));
    assert!(change(&mut ui, hosts::Message::SaveKey).is_empty(), "nothing was typed");
    change(&mut ui, hosts::Message::Key(Secret("  example-key ".into())));
    assert!(!ui.shows("example-key"));
    let sent = change(&mut ui, hosts::Message::SaveKey);
    let key = Some(Secret("example-key".into()));
    assert_eq!(sent, [Command::SetHostKey { host: "civitai.com".into(), key }]);
    assert_eq!(ui.state.hosts.key.text(), "");
    assert!(!format!("{sent:?}").contains("example-key"), "nor does it reach a log");
    ui.event(with_key("civitai.com"));
    assert!(ui.shows("Key saved"));

    // Leaving the field also forgets what was typed.
    change(&mut ui, hosts::Message::EditKey(Some("civitai.red".into())));
    change(&mut ui, hosts::Message::Key(Secret("half".into())));
    change(&mut ui, hosts::Message::EditKey(None));
    assert_eq!(ui.state.hosts.key.text(), "");
}

#[test]
fn hosts_are_added_checked_and_removed() {
    let mut ui = Ui::ready(vec![]);
    ui.send(Message::Go(Page::Settings));
    let change = |ui: &mut Ui, message| commands(ui.send(Message::Hosts(message)));
    change(&mut ui, hosts::Message::ShowAdd(true));
    change(&mut ui, hosts::Message::NewHost("models.example.org".into()));
    change(&mut ui, hosts::Message::NewKey(Secret("example-key".into())));
    let sent = change(&mut ui, hosts::Message::Add);
    let key = Some(Secret("example-key".into()));
    assert_eq!(sent, [Command::AddHost { host: "models.example.org".into(), key }]);
    assert_eq!(ui.state.hosts.new_key.text(), "");
    assert!(change(&mut ui, hosts::Message::Add).is_empty(), "it is being checked");

    let checked = |result| Event::HostChecked { host: "models.example.org".into(), result };
    ui.event(checked(Err("This site has no such interface.".into())));
    assert!(ui.shows("This site has no such interface."));
    assert_eq!(change(&mut ui, hosts::Message::Add).len(), 1);
    ui.event(checked(Ok(())));
    assert!(!ui.state.hosts.adding);

    ui.send(Message::Open(Dialog::RemoveHost("models.example.org".into())));
    let sent = commands(ui.send(Message::Confirm));
    assert_eq!(sent, [Command::RemoveHost("models.example.org".into())]);
}

#[test]
fn menus_open_one_at_a_time_and_give_the_keyboard_back() {
    let mut ui = studio();
    ui.click("Preset");
    ui.click("Photo of a place");
    assert_eq!(ui.state.menu, None);
    assert_eq!(ui.state.create.preset.as_deref(), Some("photo-scene"));
    ui.send(Message::OpenMenu(Menu::More));
    ui.send(Message::OpenMenu(Menu::Model));
    assert_eq!(ui.state.menu, Some(Menu::Model));
    let effects = ui.send(Message::Press(Press::Down));
    assert_eq!(effects, [Effect::Focus(crate::state::Target::Menu)]);
    let effects = ui.send(Message::Escape);
    assert_eq!(effects, [Effect::Focus(crate::state::Target::MenuButton(Menu::Model))]);
    // Opened with the mouse, so there is nothing to give back.
    ui.send(Message::OpenMenu(Menu::More));
    assert!(ui.send(Message::Escape).is_empty());
}

#[test]
fn a_menu_covers_what_is_below_it() {
    let mut ui = studio();
    ui.send(Message::OpenMenu(Menu::Model));
    let seed = ui.state.create.seed.clone();
    let zoom = ui.state.zoom;
    ui.interact(|ui| {
        // Between two entries of the menu, above the prompt.
        ui.point_at(iced::Point::new(500.0, 215.0));
        let lines = iced::mouse::ScrollDelta::Lines { x: 0.0, y: 3.0 };
        let _ =
            ui.simulate([iced::Event::Mouse(iced::mouse::Event::WheelScrolled { delta: lines })]);
    });
    assert_eq!((ui.state.menu, ui.state.zoom), (Some(Menu::Model), zoom));
    ui.interact(|ui| {
        ui.point_at(iced::Point::new(1200.0, 300.0));
        let _ = ui.simulate(iced_test::simulator::click());
    });
    assert_eq!((ui.state.menu, &ui.state.create.seed), (None, &seed));
}

#[test]
fn a_job_without_a_task_of_this_form_is_left_alone() {
    let mut ui = studio();
    let other = JobSpec { workflow: "image_to_3d".into(), ..spec("a", (1024, 1024), 1) };
    ui.event(Event::Job(done(9, other)));
    assert!(ui.state.library.shown.contains(&9) && !ui.state.recent().any(|job| job.id == 9));
    assert!(ui.send(act(Action::Upscale, 9)).is_empty());
    assert_eq!(workflow::parse("image_to_3d"), None);
    assert_eq!(workflow::parse("upscale").unwrap().1, Task::Upscale);
}

#[test]
fn work_for_agents_is_marked_and_can_be_switched_off() {
    let mut asked = spec("a crate", (1024, 1024), 1);
    asked.agent = Some("Claude Code".into());
    let jobs = vec![job(2, JobStatus::Queued, asked.clone()), done(1, asked)];
    let mut ui = Ui::ready(jobs);
    ui.state.queue_open = true;
    assert!(ui.shows("for Claude Code"));
    ui.state.queue_open = false;
    ui.send(Message::Locate(1));
    assert!(ui.shows("Made for") && ui.shows("Claude Code"));
    ui.send(Message::Go(Page::Settings));
    let settings = ui.state.settings.clone();
    let off = ui.send(Message::SaveSettings(Settings { agents: false, ..settings }));
    assert!(matches!(&commands(off)[..], [Command::UpdateSettings(new)] if !new.agents));
    assert!(ui.shows("claude mcp add"));
}

#[test]
fn agents_on_other_computers_connect_as_the_user_has_chosen() {
    let change = |change| Message::RemoteAgents(change);
    let mut ui = Ui::ready(vec![]);
    ui.send(Message::Go(Page::Settings));
    assert_eq!(ui.state.remote_agents(), None, "off until the user wants it");
    assert!(ui.shows("Let agents on other computers connect") && !ui.shows("Address"));

    let on = commands(ui.send(change(Remote::Enable(true))));
    assert!(matches!(&on[..], [Command::UpdateSettings(new)] if new.remote_agents.enabled));
    let wanted = ui.state.remote_agents().unwrap();
    assert_eq!((wanted.address.to_string().as_str(), wanted.folder), ("0.0.0.0:7420", None));
    assert!(ui.shows("Getting ready"));

    let door = Door { url: "http://192.168.1.5:7420/mcp".into(), key: Secret("k".repeat(64)) };
    ui.send(change(Remote::Is(Status::Open(door.clone()))));
    assert!(ui.shows("Connect Claude Code on the other computer"));
    assert!(ui.shows("http://192.168.1.5:7420/mcp") && !ui.shows(&door.key.0));
    let copied = ui.send(change(Remote::CopyCommand));
    assert!(matches!(&copied[..], [Effect::Copy(text)] if text.contains(&door.key.0)));

    // Half an address is neither used nor saved.
    for wrong in ["192.168.1.5", "0.0.0.0:0", "a:7420", ""] {
        assert!(ui.send(change(Remote::Address(wrong.into()))).is_empty());
        assert!(ui.send(change(Remote::SaveAddress)).is_empty(), "{wrong}");
        assert!(ui.shows("Enter an address and a port"));
    }
    ui.send(change(Remote::Address(" 192.168.1.5:9000 ".into())));
    assert_eq!(commands(ui.send(change(Remote::SaveAddress))).len(), 1);
    ui.send(change(Remote::Folder(Some("/home/me/game".into()))));
    let wanted = ui.state.remote_agents().unwrap();
    assert_eq!(wanted.address.to_string(), "192.168.1.5:9000");
    assert_eq!(wanted.folder, Some("/home/me/game".into()));
    assert!(ui.shows("Getting ready"), "the old command is not valid any more");
    ui.send(change(Remote::Is(Status::Failed("Another program uses it.".into()))));
    assert!(ui.shows("Another program uses it."));

    // Switching off all agents counts for these too.
    let settings = Settings { agents: false, ..ui.state.settings.clone() };
    ui.send(Message::SaveSettings(settings));
    assert_eq!(ui.state.remote_agents(), None);
    assert!(!ui.shows("Let agents on other computers connect"));
}
