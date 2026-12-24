//! Renders every page and state to PNG for a visual check:
//!
//! `LOCALPIPE_SCREENS=/some/folder cargo test -p localpipe -- --ignored screens`

use std::path::PathBuf;

use iced::Point;
use lp_core::api::{EngineState, Event, ModelState, Notice, NoticeLevel, Progress, SetupState};
use lp_core::online::{OnlineCursor, OnlinePage};
use lp_core::{AddonKind, ErrorKind, Family, Secret, Settings};

use super::*;
use crate::mcp::remote::{Door, Status};
use crate::state::actions::{Action, On};
use crate::state::create::{Message as Edit, SHAPES};
use crate::state::remote_agents::Message as Remote;
use crate::state::workflow::{Base, Use};
use crate::state::{Dialog, Menu, Page, addons, compare, hosts, library, mask, online};

const PROMPT: &str = "Misty mountain valley at sunrise, pine forest in the foreground, a small \
                      wooden cabin with a lit window, photorealistic, wide angle";
const SIZES: [(f32, f32); 2] = [(1440.0, 900.0), (1024.0, 700.0)];

fn act(action: Action, job: JobId) -> Message {
    Message::Act(On { action, job })
}

fn history() -> Vec<Job> {
    let prompts = [
        "Misty mountain valley at sunrise, pine forest, a small wooden cabin with a lit window",
        "Weathered lighthouse on a cliff, storm clouds, waves breaking on the rocks",
        "Dry riverbed at dusk",
        "Rolling hills with an old stone wall, soft evening light, telephoto lens, slight haze in \
         the distance, realistic photograph",
    ];
    (0..9)
        .map(|i| {
            let size = SHAPES[[3, 0, 1, 2][i % 4]].size;
            let seed = [71, 88, 214_748_364, 12, 3_405_691_582][i % 5] + i as i64;
            job(20 - i as i64, JobStatus::Succeeded, spec(prompts[i % 4], size, seed))
        })
        .collect()
}

fn working() -> Ui {
    let mut jobs = vec![
        job(31, JobStatus::Running, spec(PROMPT, SHAPES[3].size, 4_028_116_520)),
        job(32, JobStatus::Queued, spec(PROMPT, SHAPES[3].size, 4_028_116_521)),
        job(33, JobStatus::Queued, spec(PROMPT, SHAPES[3].size, 4_028_116_522)),
    ];
    jobs.extend(history());
    let mut ui = Ui::ready(jobs);
    ui.write_prompt(PROMPT);
    ui.send(Message::Create(Edit::Size(1360, 768)));
    ui.send(Message::Create(Edit::Images(3)));
    let progress =
        Progress { job: 31, stage: "Generate image".into(), step: Some((5, 8)), nodes: (7, 10) };
    ui.event(Event::Progress(progress));
    let preview = picture(ui.state.jobs.get(31).unwrap(), Quality::Thumbnail, 0.35);
    ui.event(Event::Preview { job: 31, image: [].into() });
    ui.send(Message::PreviewDecoded(31, Some(preview)));
    ui
}

fn setup(state: SetupState) -> Ui {
    let mut ui = Ui::with(EngineState::NotInstalled, ModelState::Missing, vec![]);
    let steps = ["Downloading the engine", "Preparing Python"];
    for step in steps {
        ui.event(Event::Setup(SetupState::Running { step: step.into() }));
        ui.event(Event::SetupLog(format!("==> {step}")));
    }
    let step = "Installing PyTorch for AMD (about 2.4 GB)";
    ui.event(Event::Setup(SetupState::Running { step: step.into() }));
    for line in [
        "==> Installing PyTorch for AMD (about 2.4 GB)",
        "Collecting rocm-sdk-core==10.2.0",
        "  Downloading rocm_sdk_core-10.2.0-py3-none-linux_x86_64.whl (612.4 MB)",
    ] {
        ui.event(Event::SetupLog(line.into()));
    }
    ui.event(Event::Setup(state));
    ui
}

fn on(page: Page, mut ui: Ui) -> Ui {
    ui.state.page = page;
    ui
}

/// Everything is installed, and there are some results.
fn complete() -> Ui {
    let mut ui = Ui::complete(history());
    ui.write_prompt(PROMPT);
    ui
}

fn loras() -> Ui {
    let mut ui = complete();
    ui.send(Message::Create(Edit::AddLora("watercolour-landscapes.safetensors".into())));
    ui.send(Message::Create(Edit::AddLora("ink-wash.safetensors".into())));
    ui
}

fn with_loras() -> Ui {
    let mut ui = complete();
    for message in [
        act(Action::Start(Use::Change), 20),
        Message::Create(Edit::AddLora("watercolour-landscapes.safetensors".into())),
        Message::Create(Edit::AddLora("ink-wash.safetensors".into())),
    ] {
        ui.send(message);
    }
    ui
}

fn editing() -> Ui {
    let mut ui = complete();
    ui.send(act(Action::Start(Use::Edit), 20));
    ui.send(Message::TakeResult(1, 19));
    ui.write_prompt("Put the lighthouse from picture 2 on the hill in picture 1, keep the light");
    ui
}

fn masking() -> Ui {
    let mut ui = complete();
    ui.send(act(Action::Start(Use::Repaint), 20));
    let points = [(0.2, 0.6), (0.32, 0.55), (0.45, 0.62), (0.55, 0.5)];
    ui.send(Message::Mask(mask::Message::Begin { at: points[0], erase: false }));
    for point in points {
        ui.send(Message::Mask(mask::Message::Move(point)));
    }
    ui.send(Message::Mask(mask::Message::End));
    ui.write_prompt("A small stone bridge over a stream");
    ui
}

fn comparing() -> Ui {
    let mut ui = complete();
    let source = ui.state.jobs.get(20).unwrap().clone();
    let mut change = crate::state::actions::variations(&source).remove(0);
    change.params.insert("seed".into(), lp_core::ParamValue::Int(4_711));
    ui.event(Event::Job(job(50, JobStatus::Succeeded, change)));
    ui.send(act(Action::Compare, 50));
    ui
}

fn library(count: i64) -> Ui {
    let jobs = (0..count).map(|index| {
        let id = 100 + count - 1 - index;
        let shape = SHAPES[[0, 3, 1, 0, 2][index as usize % 5]].size;
        let prompts = ["Misty mountain valley at sunrise", "Rolling hills with an old stone wall"];
        let spec = spec(prompts[index as usize % 2], shape, index * 7 + 3);
        Job { favourite: index % 9 == 1, ..job(id, JobStatus::Succeeded, spec) }
    });
    on(Page::Library, Ui::complete(jobs.collect()))
}

fn select(kind: AddonKind, file: &str) -> Message {
    Message::Addons(addons::Message::Select(Some(addons::Id { kind, file: file.into() })))
}

fn online_message(message: online::Message) -> Message {
    Message::Addons(addons::Message::Online(message))
}

/// The search page. With results if there is a download state, which is that of the first one.
fn online(results: Option<Option<ModelState>>) -> Ui {
    let mut ui = on(Page::Addons, complete());
    ui.send(Message::FindOnline(AddonKind::Lora));
    let Some(download) = results else { return ui };
    ui.send(online_message(online::Message::Search));
    let models = [0, 1, 2, 4, 5, 6, 7, 9, 10, 11, 12, 14, 15, 16, 17, 19, 20, 21, 22, 24];
    let models = models.map(|index| shop::invented(index, AddonKind::Lora, &Family::ZImage));
    let next = Some(OnlineCursor([("civitai.com".to_owned(), "2".to_owned())].into()));
    let page = OnlinePage { models: models.into(), next, hidden: 5, problems: vec![] };
    let request = ui.state.addons.online.request;
    ui.event(Event::Online { request, result: Ok(page) });
    if let Some(state) = download {
        ui.send(online_message(online::Message::Select(0)));
        let (model, version) = ui.state.addons.online.open().unwrap();
        let source = model.source(version);
        ui.event(Event::AddonDownload { source, state });
    }
    ui
}

fn screens() -> Vec<(&'static str, Ui)> {
    let after = |mut ui: Ui, messages: Vec<Message>| {
        for message in messages {
            ui.send(message);
        }
        ui
    };
    let missing = ModelState::Missing;
    let running = SetupState::Running { step: "Installing PyTorch for AMD (about 2.4 GB)".into() };
    let gave_up = EngineState::Failed {
        message: "The engine stopped three times in a row. This is often caused by a driver \
                  update that needs a restart of the computer."
            .into(),
        log_tail: "Total VRAM 16368 MB, total RAM 64211 MB\npytorch version: 2.16.0+rocm10.2\n\
                   HSA_STATUS_ERROR_OUT_OF_RESOURCES: The runtime failed to allocate the \
                   necessary resources.\nAborted (core dumped)"
            .into(),
    };
    let oom = || failed(41, ErrorKind::OutOfMemory, spec(PROMPT, SHAPES[3].size, 12));
    let crashed = failed(40, ErrorKind::EngineCrashed, spec("An old fox", SHAPES[0].size, 9));

    let models = {
        let mut ui = on(Page::Models, Ui::ready(vec![]));
        for (id, state) in [
            (
                "birefnet",
                ModelState::Failed {
                    message: "The connection was lost. Try again to continue.".into(),
                },
            ),
            (
                "trellis2-int8",
                ModelState::Downloading {
                    done: 3_100_000_000,
                    total: 8_509_913_356,
                    bytes_per_second: 48_000_000,
                },
            ),
            ("trellis2-bf16", ModelState::Paused { done: 1_200_000_000, total: 10_338_297_616 }),
        ] {
            ui.event(Event::Model { id: id.into(), state });
        }
        ui
    };
    let changed = Settings { live_preview: false, reserve_vram_gb: 2.5, ..Settings::default() };
    let notices = {
        let mut ui = Ui::ready(history());
        for (level, text) in [
            (NoticeLevel::Info, "Z-Image-Turbo is ready to use."),
            (NoticeLevel::Error, "The disk is almost full. Free some space before you continue."),
        ] {
            ui.event(Event::Notice(Notice { level, text: text.into() }));
        }
        ui
    };
    let mut queue_failed = vec![oom(), crashed];
    queue_failed.extend(history());

    vec![
        ("01-connecting", Ui::new()),
        ("02-setup-welcome", Ui::with(EngineState::NotInstalled, missing.clone(), vec![])),
        ("03-setup-running", setup(running)),
        (
            "04-setup-failed",
            setup(SetupState::Failed {
                message:
                    "The download server could not be reached. Check your internet connection \
                      and try again."
                        .into(),
            }),
        ),
        ("05-first-models", {
            let mut ui = Ui::with(EngineState::NotInstalled, missing.clone(), vec![]);
            ui.event(Event::Engine(EngineState::Starting));
            ui
        }),
        ("10-create-empty", Ui::ready(vec![])),
        ("11-create-missing-model", Ui::with(EngineState::Stopped, missing, vec![])),
        ("12-create-running", working()),
        (
            "13-create-result",
            after(
                Ui::ready(history()),
                vec![act(Action::Reuse, 20), Message::Create(Edit::ToggleAdvanced)],
            ),
        ),
        (
            "14-create-portrait",
            after(Ui::ready(history()), vec![Message::ShowResult(18), act(Action::Reuse, 18)]),
        ),
        (
            "15-create-out-of-memory",
            Ui::ready({
                let mut jobs = vec![oom()];
                jobs.extend(history());
                jobs
            }),
        ),
        ("16-create-engine-stopped", {
            let waiting = job(1, JobStatus::Queued, spec(PROMPT, SHAPES[0].size, 5));
            Ui::with(EngineState::Stopped, ModelState::Installed, vec![waiting])
        }),
        ("17-create-notices", notices),
        ("18-create-menu-model", after(complete(), vec![Message::OpenMenu(Menu::Model)])),
        ("19-create-menu-picture", after(complete(), vec![Message::OpenMenu(Menu::Picture(0))])),
        (
            "1a-create-preset",
            after(
                complete(),
                vec![
                    Message::Create(Edit::Preset(Some("photo-scene".into()))),
                    Message::Create(Edit::ToggleFullText),
                ],
            ),
        ),
        ("1b-create-change", with_loras()),
        ("1k-create-loras", loras()),
        ("1l-create-repaint-empty", after(complete(), vec![act(Action::Start(Use::Repaint), 20)])),
        ("1m-create-change-large-mask", after(masking(), vec![Message::ZoomStep(true)])),
        ("1c-create-edit", editing()),
        ("1d-create-mask", masking()),
        (
            "1e-create-pose",
            after(
                complete(),
                vec![act(Action::Start(Use::Change), 19), Message::Create(Edit::Use(Use::Pose))],
            ),
        ),
        (
            "1f-create-sdxl",
            after(
                complete(),
                vec![
                    Message::Create(Edit::Model(Base::Checkpoint(
                        "meadow-realistic.safetensors".into(),
                    ))),
                    Message::Create(Edit::ToggleAdvanced),
                ],
            ),
        ),
        ("1g-create-menu-lora", after(complete(), vec![Message::OpenMenu(Menu::Lora)])),
        ("1h-create-menu-more", after(complete(), vec![Message::OpenMenu(Menu::More)])),
        (
            "1i-create-gated",
            after(Ui::ready(history()), vec![Message::Create(Edit::Model(Base::Flux))]),
        ),
        ("1j-create-needs-models", after(Ui::ready(history()), vec![act(Action::Upscale, 20)])),
        ("70-compare-divider", after(comparing(), vec![])),
        (
            "71-compare-beside",
            after(
                comparing(),
                vec![Message::Compare(compare::Message::Layout(compare::Layout::SideBySide))],
            ),
        ),
        ("80-library", library(400)),
        (
            "81-library-detail",
            after(library(400), vec![Message::Library(library::Message::Click(499))]),
        ),
        (
            "82-library-selection",
            after(
                library(400),
                vec![
                    Message::Library(library::Message::Click(499)),
                    Message::Library(library::Message::Mark(497)),
                    Message::Library(library::Message::Mark(494)),
                ],
            ),
        ),
        (
            "83-library-delete",
            after(
                library(400),
                vec![
                    Message::Library(library::Message::Click(499)),
                    Message::Library(library::Message::Mark(497)),
                    Message::DeleteSelected,
                ],
            ),
        ),
        ("84-library-empty", on(Page::Library, Ui::ready(vec![]))),
        (
            "85-library-nothing-found",
            after(
                library(40),
                vec![Message::Library(library::Message::Search("submarine".into()))],
            ),
        ),
        ("90-addons", on(Page::Addons, complete())),
        (
            "91-addons-detail",
            after(
                on(Page::Addons, complete()),
                vec![
                    select(AddonKind::Lora, "watercolour-landscapes.safetensors"),
                    Message::Addons(addons::Message::Words("watercolour wash, soft paper".into())),
                ],
            ),
        ),
        (
            "92-addons-unknown",
            after(
                on(Page::Addons, complete()),
                vec![select(AddonKind::Lora, "my_training_run_03.safetensors")],
            ),
        ),
        ("93-addons-empty", on(Page::Addons, Ui::ready(vec![]))),
        ("94-online-start", on(Page::Addons, online(None))),
        ("95-online-results", online(Some(None))),
        (
            "96-online-detail",
            after(online(Some(None)), vec![online_message(online::Message::Select(1))]),
        ),
        (
            "97-online-downloading",
            online(Some(Some(ModelState::Downloading {
                done: 61_000_000,
                total: 180_000_000,
                bytes_per_second: 24_000_000,
            }))),
        ),
        (
            "98-online-refused",
            online(Some(Some(ModelState::Failed {
                message:
                    "civitai.com asks for an account. Add an API key for it in Settings and try \
                      again."
                        .into(),
            }))),
        ),
        (
            "99-online-paid",
            after(online(Some(None)), vec![online_message(online::Message::Select(5))]),
        ),
        (
            "42-settings-key",
            after(
                on(Page::Settings, Ui::ready(vec![])),
                vec![
                    Message::EnterKey("civitai.com".into()),
                    Message::Hosts(hosts::Message::Key(Secret("0123456789abcdef".into()))),
                ],
            ),
        ),
        (
            "43-settings-add-site",
            after(
                on(Page::Settings, Ui::ready(vec![])),
                vec![
                    Message::Hosts(hosts::Message::ShowAdd(true)),
                    Message::Hosts(hosts::Message::NewHost("not a host".into())),
                    Message::Hosts(hosts::Message::Add),
                ],
            ),
        ),
        ("20-queue-working", after(working(), vec![Message::ToggleQueue])),
        (
            "21-queue-failed",
            after(Ui::ready(queue_failed), vec![Message::ToggleQueue, Message::ToggleDetail(41)]),
        ),
        ("22-queue-empty", after(on(Page::Models, Ui::ready(vec![])), vec![Message::ToggleQueue])),
        ("30-models", models),
        (
            "31-models-delete",
            after(
                on(Page::Models, Ui::ready(vec![])),
                vec![Message::Open(Dialog::DeleteModel("z-image-turbo-int8".into()))],
            ),
        ),
        ("40-settings", on(Page::Settings, Ui::ready(vec![]))),
        (
            "41-settings-restart",
            after(on(Page::Settings, Ui::ready(vec![])), vec![Message::SaveSettings(changed)]),
        ),
        ("43-settings-whole-page", remote_agents()),
        (
            "50-engine-failed",
            after(
                Ui::with(gave_up, ModelState::Installed, history()),
                vec![Message::Open(Dialog::EngineFailure)],
            ),
        ),
        ("51-closing", after(Ui::ready(history()), vec![Message::CloseRequested])),
        ("52-lost-backend", after(Ui::ready(vec![]), vec![Message::BackendClosed])),
    ]
}

#[test]
#[ignore = "writes images for a visual check"]
fn screens_to_png() {
    let folder = std::env::var_os("LOCALPIPE_SCREENS")
        .map_or_else(|| std::env::temp_dir().join("localpipe-screens"), PathBuf::from);
    let only = std::env::var("LOCALPIPE_ONLY").unwrap_or_default();
    std::fs::create_dir_all(&folder).unwrap();
    let made = screens().into_iter().chain(studio_screens::screens());
    let made = made.chain(skeleton_screens::screens());
    let later = materials_screens::screens().into_iter().chain(training_screens::screens());
    let wanted = |name: &str| name.contains(&only);
    let made = made.filter(|(name, _)| wanted(name));
    let later = later.filter(|(name, _)| wanted(name)).map(|(name, make)| (name, make()));
    for (name, mut ui) in made.chain(later) {
        // Tall enough for everything that has to be scrolled to otherwise.
        let sizes =
            if name.ends_with("whole-page") { SIZES.map(|(w, _)| (w, 1900.0)) } else { SIZES };
        for (width, height) in sizes {
            let file = folder.join(format!("{name}-{width}x{height}.png"));
            ui.settle((width, height).into());
            save(&ui, (width, height), None, file);
        }
    }
    if only.is_empty() {
        let hovered = folder.join("60-hover-1440x900.png");
        save(&working(), SIZES[0], Some(Point::new(390.0, 790.0)), hovered);
        let (_, pixels) = focus::press_focused(&working(), SIZES[0].into(), 7, None);
        let focused = folder.join("61-focus-1440x900.png");
        image::save_buffer(focused, &pixels, 2880, 1800, image::ColorType::Rgba8).unwrap();
    }
}

pub fn save(ui: &Ui, size: (f32, f32), cursor: Option<Point>, file: PathBuf) {
    let mut simulator = ui.simulator(size.into());
    if let Some(cursor) = cursor {
        simulator.point_at(cursor);
    }
    // A graphics card gets large pictures and 3D models in the background, some frames later.
    if std::env::var("ICED_TEST_BACKEND").is_ok_and(|backend| backend == "wgpu") {
        for _ in 0..6 {
            simulator.snapshot(&crate::theme::theme()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }
    let snapshot = simulator.snapshot(&crate::theme::theme()).unwrap();
    // `matches_image` adds the renderer's name and only writes files that do not exist.
    let temporary = tempfile::tempdir().unwrap();
    assert!(snapshot.matches_image(temporary.path().join("screen.png")).unwrap());
    let written = std::fs::read_dir(temporary.path()).unwrap().next().unwrap().unwrap().path();
    std::fs::copy(written, file).unwrap();
}

/// Settings that let agents on other computers connect.
fn remote_agents() -> Ui {
    let mut ui = on(Page::Settings, Ui::ready(vec![]));
    let url = "http://192.168.1.5:7420/mcp".into();
    let door = Door { url, key: Secret("k".repeat(64)) };
    for change in [
        Remote::Enable(true),
        Remote::Folder(Some("/home/me/projects/moon-harbour".into())),
        Remote::Is(Status::Open(door)),
    ] {
        ui.send(Message::RemoteAgents(change));
    }
    ui
}
