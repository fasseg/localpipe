use std::sync::Arc;

use iced::event::Status;
use iced::keyboard::{Key, Modifiers, key::Named};
use lp_core::api::{
    Command, EngineState, Event, ModelState, Notice, NoticeLevel, Progress, SetupState,
};
use lp_core::{ErrorKind, JobStatus, ParamValue, Settings};

use super::*;
use crate::app::shortcut;
use crate::state::create::{Blocked, Message as Edit, SHAPES, Shown};
use crate::state::{Dialog, Menu, Page, Screen, Target};

const SQUARE: (u32, u32) = (1024, 1024);
const MODEL: &str = "z-image-turbo-int8";

fn text(value: &str) -> ParamValue {
    ParamValue::Text(value.into())
}

fn create(edit: Edit) -> Message {
    Message::Create(edit)
}

#[test]
fn every_preset_fits_the_model() {
    for preset in SHAPES {
        let (width, height) = preset.size;
        assert!(width % 16 == 0 && height % 16 == 0, "{}", preset.name);
        let megapixels = f64::from(width * height) / f64::from(1024 * 1024);
        assert!((0.95..=1.05).contains(&megapixels), "{}: {megapixels}", preset.name);
    }
}

#[test]
fn generate_sends_all_parameters() {
    let mut ui = Ui::ready(vec![]);
    ui.write_prompt("  a red fox\nin the snow ");
    ui.click("Wide");
    ui.send(create(Edit::Seed("42".into())));
    ui.click("Advanced");
    ui.send(create(Edit::Steps(12)));
    let jobs = enqueued(ui.click("Generate"));
    let [job] = &jobs[..] else { panic!("{jobs:?}") };
    assert_eq!(job.workflow, "text_to_image");
    assert_eq!(job.title, "a red fox in the snow");
    let expected = [
        ("prompt", text("a red fox\nin the snow")),
        ("width", ParamValue::Int(1360)),
        ("height", ParamValue::Int(768)),
        ("batch", ParamValue::Int(1)),
        ("seed", ParamValue::Int(42)),
        ("steps", ParamValue::Int(12)),
    ];
    assert_eq!(job.params, expected.map(|(k, v)| (k.to_owned(), v)).into());
}

#[test]
fn several_images_become_single_jobs_with_consecutive_seeds() {
    let mut ui = Ui::ready(vec![]);
    ui.write_prompt("a fox");
    ui.send(create(Edit::Seed("999999999999999999".into())));
    ui.send(create(Edit::Images(4)));
    let jobs = enqueued(ui.click("Generate 4 images"));
    let seeds: Vec<_> = jobs.iter().map(|job| &job.params["seed"]).collect();
    let first = 999_999_999_999_999_999;
    let expected = [0, 1, 2, 3].map(|i| ParamValue::Int(first + i));
    assert_eq!(seeds, expected.iter().collect::<Vec<_>>());
    assert!(jobs.iter().all(|job| job.params["batch"] == ParamValue::Int(1)));
}

#[test]
fn the_shown_seed_is_used_and_only_a_locked_one_stays() {
    let mut ui = Ui::ready(vec![]);
    ui.write_prompt("a fox");
    let shown = ui.state.create.seed.clone();
    let used = enqueued(ui.send(Message::Generate)).remove(0).params["seed"].clone();
    assert_eq!(used, ParamValue::Int(shown.parse().unwrap()));
    assert_ne!(ui.state.create.seed, shown);

    ui.send(create(Edit::ToggleSeedLock));
    let locked = ui.state.create.seed.clone();
    ui.send(Message::Generate);
    assert_eq!(ui.state.create.seed, locked);
    ui.send(create(Edit::RollSeed));
    assert_ne!(ui.state.create.seed, locked);
    assert!(ui.state.create.seed_locked);
}

#[test]
fn typing_a_seed_locks_it_and_ignores_other_characters() {
    let mut ui = Ui::ready(vec![]);
    ui.write_prompt("a fox");
    ui.send(create(Edit::Seed("-1 2x3".into())));
    assert_eq!((ui.state.create.seed.as_str(), ui.state.create.seed_locked), ("123", true));
    ui.send(create(Edit::Seed("abc".into())));
    assert_eq!(ui.state.specs(), Err(Blocked::InvalidSeed));
    assert!(ui.shows("Enter a seed"));
}

#[test]
fn nothing_is_generated_without_a_prompt() {
    let mut ui = Ui::ready(vec![]);
    ui.write_prompt("  \n ");
    assert!(ui.click("Generate").is_empty());
    assert!(ui.send(Message::Generate).is_empty());
    assert!(ui.shows("Write a prompt to start"));
}

#[test]
fn generate_starts_a_stopped_engine() {
    let mut ui = Ui::with(EngineState::Stopped, ModelState::Installed, vec![]);
    ui.write_prompt("a fox");
    let sent = commands(ui.click("Generate"));
    assert!(matches!(&sent[..], [Command::StartEngine, Command::Enqueue(_)]), "{sent:?}");
}

#[test]
fn a_missing_model_is_explained_and_can_be_downloaded_from_create() {
    let mut ui = Ui::with(EngineState::Ready, ModelState::Missing, vec![]);
    ui.write_prompt("a fox");
    assert!(ui.shows("Z-Image-Turbo is needed first"));
    assert!(ui.click("Generate").is_empty());
    let sent = commands(ui.click("Download model"));
    assert_eq!(sent, [Command::DownloadModel(MODEL.into())]);

    let state =
        ModelState::Downloading { done: 1, total: 12_000_000_000, bytes_per_second: 100_000_000 };
    ui.event(Event::Model { id: MODEL.into(), state });
    assert!(ui.shows("about 2 min left"));
    // A second click must not start it twice.
    assert!(ui.send(Message::DownloadMissing).is_empty());
    ui.event(Event::Model { id: MODEL.into(), state: ModelState::Installed });
    assert_eq!(enqueued(ui.click("Generate")).len(), 1);
}

#[test]
fn out_of_memory_offers_a_retry_with_less_memory() {
    let job = failed(7, ErrorKind::OutOfMemory, spec("a fox", SQUARE, 1));
    let retry = Command::Retry { job: 7, low_memory: true };

    let mut ui = Ui::ready(vec![job.clone()]);
    assert!(ui.shows("Not enough graphics memory"));
    assert_eq!(commands(ui.click("Retry with less memory")), [retry.clone()]);

    let mut ui = Ui::ready(vec![job]);
    ui.state.page = Page::Models;
    ui.send(Message::ToggleQueue);
    assert_eq!(commands(ui.click("Retry with less memory")), [retry]);
}

#[test]
fn other_failures_offer_a_plain_retry_and_their_detail() {
    let mut ui = Ui::ready(vec![failed(7, ErrorKind::EngineCrashed, spec("a fox", SQUARE, 1))]);
    assert!(!ui.shows("Retry with less memory"));
    let sent = commands(ui.click("Try again"));
    assert_eq!(sent, [Command::Retry { job: 7, low_memory: false }]);

    ui.send(Message::ToggleQueue);
    assert!(!ui.shows("lumina/model.py"));
    ui.click("Show details");
    assert!(ui.shows("lumina/model.py"));
}

#[test]
fn deleting_a_model_needs_a_confirmation() {
    let mut ui = Ui::ready(vec![]);
    let ask = Message::Open(Dialog::DeleteModel(MODEL.into()));
    ui.state.page = Page::Models;

    assert_eq!(ui.send(ask.clone()), [Effect::Focus(Target::Dialog)]);
    assert!(ui.shows("Delete Z-Image-Turbo?"));
    assert!(ui.click("Keep it").is_empty());
    assert_eq!(ui.state.dialog, None);

    ui.send(ask.clone());
    assert!(ui.send(Message::Escape).is_empty());
    assert!(ui.send(Message::Confirm).is_empty(), "nothing is open any more");

    ui.send(ask);
    assert_eq!(commands(ui.click("Delete")), [Command::DeleteModel(MODEL.into())]);
}

#[test]
fn a_dialog_blocks_the_page_below_it() {
    let mut ui = Ui::ready(vec![]);
    ui.write_prompt("a fox");
    ui.send(Message::Open(Dialog::DeleteModel(MODEL.into())));
    assert!(ui.send(Message::Generate).is_empty());
    ui.send(Message::Go(Page::Settings));
    assert_eq!(ui.state.page, Page::Create);
}

#[test]
fn stopping_the_engine_asks_only_while_an_image_is_made() {
    let mut ui = Ui::ready(vec![]);
    assert_eq!(commands(ui.send(Message::StopEngine)), [Command::StopEngine]);

    let mut ui = Ui::ready(vec![job(1, JobStatus::Running, spec("a fox", SQUARE, 1))]);
    assert!(commands(ui.send(Message::StopEngine)).is_empty());
    assert_eq!(commands(ui.click("Stop engine")), [Command::StopEngine]);
}

#[test]
fn only_some_settings_ask_for_a_restart() {
    let hint = "Restart the engine to apply";
    let mut ui = Ui::ready(vec![]);
    ui.state.page = Page::Settings;
    let settings = ui.state.settings.clone();

    let harmless = Settings { unload_after_minutes: 30, ..settings.clone() };
    let sent = commands(ui.send(Message::SaveSettings(harmless.clone())));
    assert_eq!(sent, [Command::UpdateSettings(harmless.clone())]);
    assert!(!ui.shows(hint));

    ui.send(Message::SaveSettings(Settings { live_preview: false, ..harmless.clone() }));
    assert!(ui.shows(hint));
    assert_eq!(commands(ui.click("Restart engine")), [Command::RestartEngine]);
    ui.event(Event::Engine(EngineState::Starting));
    ui.event(Event::Engine(EngineState::Ready));
    assert!(!ui.shows(hint));

    // Undoing a change makes the restart unnecessary again.
    ui.send(Message::SaveSettings(harmless));
    assert!(ui.state.needs_restart());
    ui.send(Message::SaveSettings(Settings { live_preview: false, ..settings.clone() }));
    assert!(!ui.state.needs_restart());

    // A stopped engine reads the new settings when it starts.
    ui.event(Event::Engine(EngineState::Stopped));
    ui.send(Message::SaveSettings(settings));
    assert!(!ui.state.needs_restart());
}

#[test]
fn dragging_a_slider_saves_once() {
    let mut ui = Ui::ready(vec![]);
    for gb in [2.0, 2.5, 3.0] {
        let settings = Settings { reserve_vram_gb: gb, ..ui.state.settings.clone() };
        assert!(ui.send(Message::EditSettings(settings)).is_empty());
    }
    let sent = commands(ui.send(Message::CommitSettings));
    assert!(matches!(&sent[..], [Command::UpdateSettings(s)] if s.reserve_vram_gb == 3.0));
}

#[test]
fn first_run_leads_from_setup_to_the_model_to_create() {
    let mut ui = Ui::with(EngineState::NotInstalled, ModelState::Missing, vec![]);
    assert!(ui.shows("Welcome") && ui.shows("/home/me/localpipe"));
    assert_eq!(commands(ui.click("Install the engine")), [Command::RunSetup]);

    let step = |step: &str| Event::Setup(SetupState::Running { step: step.into() });
    ui.event(step("Downloading the engine"));
    ui.event(step("Preparing Python"));
    ui.event(Event::SetupLog("Using CPython 3.13".into()));
    assert!(ui.shows("Downloading the engine") && ui.shows("Preparing Python"));
    assert!(!ui.shows("Using CPython"));
    ui.click("Show log");
    assert!(ui.shows("Using CPython 3.13"));

    ui.event(Event::Setup(SetupState::Failed { message: "No connection".into() }));
    assert!(ui.shows("No connection"));
    assert_eq!(commands(ui.click("Try again")), [Command::RunSetup]);
    ui.event(step("Downloading the engine"));
    assert_eq!(ui.state.setup_steps.len(), 1);
    assert_eq!(commands(ui.click("Cancel")), [Command::CancelSetup]);
    ui.event(Event::Setup(SetupState::Idle));
    assert!(ui.shows("Welcome"));

    ui.event(Event::Engine(EngineState::Stopped));
    assert_eq!(ui.state.screen, Screen::FirstModels);
    assert_eq!(commands(ui.click("Download")), [Command::DownloadModel(MODEL.into())]);
    ui.event(Event::Model { id: MODEL.into(), state: ModelState::Waiting });
    ui.click("Continue");
    assert_eq!((&ui.state.screen, ui.state.page), (&Screen::Main, Page::Create));
}

#[test]
fn reuse_settings_restores_the_form_exactly() {
    let done = job(3, JobStatus::Succeeded, spec("an old boat", SHAPES[1].size, 77));
    let original = done.spec.clone();
    let mut ui = Ui::ready(vec![done]);
    ui.write_prompt("something else");
    ui.send(create(Edit::Images(5)));
    ui.send(Message::OpenMenu(Menu::More));
    ui.click("Reuse settings");
    assert!(ui.state.create.seed_locked);
    assert_eq!(enqueued(ui.click("Generate")), [original]);
}

#[test]
fn the_canvas_follows_the_queue_until_a_result_is_chosen() {
    let old = job(1, JobStatus::Succeeded, spec("old", SQUARE, 1));
    let mut ui = Ui::ready(vec![old]);
    let shown = |ui: &Ui| ui.state.shown_job().map(|job| job.id);
    assert_eq!(shown(&ui), Some(1));
    ui.event(Event::Job(job(2, JobStatus::Running, spec("new", SQUARE, 2))));
    assert_eq!(shown(&ui), Some(2));
    ui.send(Message::ShowResult(1));
    assert_eq!(shown(&ui), Some(1));
    ui.event(Event::Job(job(2, JobStatus::Succeeded, spec("new", SQUARE, 2))));
    assert_eq!(shown(&ui), Some(1), "a finished job must not replace what the user looks at");
    ui.event(Event::JobRemoved(1));
    assert_eq!((shown(&ui), ui.state.create.shown), (Some(2), Shown::Latest));

    let folder = "/home/me/localpipe/library/images".into();
    ui.click("More");
    assert_eq!(ui.click("Open folder"), [Effect::OpenFolder(folder)]);
}

#[test]
fn only_the_newest_preview_is_decoded() {
    let mut ui = Ui::ready(vec![job(1, JobStatus::Running, spec("a fox", SQUARE, 1))]);
    let bytes = |n: u8| Arc::<[u8]>::from([n]);
    let preview = |n| Event::Preview { job: 1, image: bytes(n) };
    assert_eq!(ui.event(preview(1)), [Effect::DecodePreview(1, bytes(1))]);
    assert!(ui.event(preview(2)).is_empty(), "one decoder at a time");
    assert!(ui.event(preview(3)).is_empty());
    let decoded = Message::PreviewDecoded(1, None);
    assert_eq!(ui.send(decoded.clone()), [Effect::DecodePreview(1, bytes(3))]);
    assert!(ui.send(decoded).is_empty());

    // A preview that arrives after its job was cancelled is dropped.
    let late = picture(ui.state.jobs.get(1).unwrap(), Quality::Thumbnail, 0.0);
    ui.event(Event::Job(job(1, JobStatus::Cancelled, spec("a fox", SQUARE, 1))));
    ui.send(Message::PreviewDecoded(1, Some(late)));
    assert!(ui.state.preview.is_none());
}

#[test]
fn the_image_cache_stays_bounded() {
    let mut ui = Ui::ready(vec![]);
    for id in 1..=300 {
        ui.event(Event::Job(job(id, JobStatus::Succeeded, spec("a fox", (64, 64), id))));
        ui.send(Message::ShowResult(id));
    }
    assert!(ui.state.images.len() <= 166, "{}", ui.state.images.len());
    let newest = ui.state.output(ui.state.jobs.get(300).unwrap()).unwrap();
    assert!(ui.state.images.ready(&newest, Quality::Full).is_some());
}

#[test]
fn jobs_stay_in_queue_order() {
    let make = |id, status| job(id, status, spec("a", SQUARE, id));
    let mut ui = Ui::ready(vec![]);
    for (id, status) in [
        (1, JobStatus::Queued),
        (2, JobStatus::Queued),
        (3, JobStatus::Queued),
        (1, JobStatus::Running),
        (1, JobStatus::Succeeded),
        (2, JobStatus::Running),
        (2, JobStatus::Failed),
        (3, JobStatus::Running),
        (1, JobStatus::Queued),
        (4, JobStatus::Queued),
    ] {
        ui.event(Event::Job(make(id, status)));
    }
    let order: Vec<_> = ui.state.jobs.iter().map(|job| job.id).collect();
    assert_eq!(order, [3, 1, 4, 2]);
}

#[test]
fn the_queue_reports_progress_and_cancels() {
    let mut ui = Ui::ready(vec![job(1, JobStatus::Running, spec("a fox", SQUARE, 1))]);
    let progress =
        Progress { job: 1, stage: "Generate image".into(), step: Some((5, 8)), nodes: (7, 10) };
    ui.event(Event::Progress(progress));
    assert!(ui.shows("Step 5 of 8") && ui.shows("12 s"));
    assert_eq!(commands(ui.click("Cancel")), [Command::Cancel(1)]);
    ui.event(Event::Job(job(1, JobStatus::Cancelled, spec("a fox", SQUARE, 1))));
    assert!(ui.state.progress.is_empty());

    ui.click("Queue");
    assert_eq!(commands(ui.click("Clear finished")), [Command::ClearFinished]);
}

#[test]
fn notices_disappear_but_errors_stay() {
    let mut ui = Ui::ready(vec![]);
    let notice = |level, text: &str| Event::Notice(Notice { level, text: text.into() });
    ui.event(notice(NoticeLevel::Info, "Saved"));
    ui.event(notice(NoticeLevel::Error, "Disk full"));
    assert!(ui.shows("Saved") && ui.state.needs_clock());
    ui.send(Message::Tick(NOW + 60));
    assert!(!ui.shows("Saved") && ui.shows("Disk full"));
    assert!(!ui.state.needs_clock());
}

#[test]
fn closing_waits_for_the_backend() {
    let mut ui = Ui::ready(vec![]);
    let effects = ui.send(Message::CloseRequested);
    assert_eq!(effects, [Effect::Send(Command::Shutdown), Effect::StartExitTimer]);
    assert!(ui.shows("Closing…"));
    assert_eq!(ui.send(Message::BackendClosed), [Effect::Exit]);

    // Closing again means the user does not want to wait.
    assert_eq!(ui.send(Message::CloseRequested), [Effect::Exit]);
}

#[test]
fn a_lost_backend_is_explained() {
    let mut ui = Ui::ready(vec![]);
    assert!(ui.send(Message::BackendClosed).is_empty());
    assert!(ui.shows("Something went wrong"));
    assert_eq!(ui.click("Close localpipe"), [Effect::Exit]);
}

#[test]
fn keyboard_shortcuts() {
    let key = |key: Key, modifiers| shortcut(&key, modifiers, Status::Ignored);
    let enter = Key::Named(Named::Enter);
    assert!(matches!(key(enter.clone(), Modifiers::CTRL), Some(Message::Generate)));
    assert!(key(enter.clone(), Modifiers::empty()).is_none());
    // The prompt editor handles it itself, so it must not run twice.
    assert!(shortcut(&enter, Modifiers::CTRL, Status::Captured).is_none());
    assert!(matches!(key(Key::Named(Named::Escape), Modifiers::empty()), Some(Message::Escape)));
    let pages = [
        ("1", Page::Create),
        ("2", Page::Studio),
        ("3", Page::Materials),
        ("4", Page::Library),
        ("7", Page::Settings),
    ];
    for (digit, page) in pages {
        let message = key(Key::Character(digit.into()), Modifiers::CTRL);
        assert!(matches!(message, Some(Message::Go(p)) if p == page));
    }
    assert!(key(Key::Character("8".into()), Modifiers::CTRL).is_none());
    assert!(key(Key::Character("1".into()), Modifiers::empty()).is_none());
}
