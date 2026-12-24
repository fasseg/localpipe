//! Every state of the page that makes LoRAs, for `screens.rs`: `LOCALPIPE_ONLY=lora`.

use std::path::PathBuf;

use lp_core::Training;
use lp_core::api::{Event, Progress};
use lp_core::training::{Kept, Stage, TrainingSettings};

use super::training::{
    MIRA, RUN, finished, found, learned, mira, opened, own, run, tested, without_texts,
};
use super::*;
use crate::state::training::{Found, Message as Edit, Step};
use crate::state::{Dialog, Menu, Page, library};

fn at(mut ui: Ui, step: Step) -> Ui {
    ui.train(Edit::Show(step));
    ui
}

fn after(mut ui: Ui, messages: Vec<Edit>) -> Ui {
    messages.into_iter().for_each(|message| drop(ui.train(message)));
    ui
}

fn progress(job: JobId, stage: &str, step: Option<(u32, u32)>) -> Event {
    Event::Progress(Progress { job, stage: stage.into(), step, nodes: (3, 4) })
}

/// Half way through a run.
fn training() -> Ui {
    let training = mira(12);
    let mut jobs = vec![run(&training, JobStatus::Running)];
    jobs.push(job(120, JobStatus::Queued, spec("A stone bridge in the fog", (1360, 768), 3)));
    let mut ui = opened(training, jobs);
    ui.event(progress(RUN, "Train", Some((0, 600))));
    ui.state.now += 300;
    ui.event(progress(RUN, "Train", Some((230, 600))));
    ui
}

fn stopped(status: JobStatus) -> Ui {
    let training = learned(mira(12), RUN, 300);
    let job = match status {
        JobStatus::Failed => {
            let message = "The graphics card ran out of memory. Close other programs that use it, \
                           such as games, and go on: nothing up to the last saved step is lost. \
                           If that does not help, start again with a smaller picture size.";
            let run = failed(RUN, ErrorKind::OutOfMemory, training.train().unwrap());
            let error = run.error.map(|error| JobError { message: message.into(), ..error });
            Job { error, ..run }
        }
        status => run(&training, status),
    };
    opened(training, vec![job])
}

fn testing(ready: usize) -> Ui {
    let training = learned(mira(12), RUN, 600);
    let mut jobs = vec![run(&training, JobStatus::Succeeded)];
    jobs.extend(tested(&training, ready));
    opened(training, jobs)
}

fn kept() -> Ui {
    let training = learned(mira(12), RUN, 600);
    let mut jobs = vec![run(&training, JobStatus::Succeeded)];
    jobs.extend(tested(&training, usize::MAX));
    let stage = Stage { run: RUN, step: 500 };
    let kept = vec![Kept { stage, file: "low-poly-props.safetensors".into() }];
    opened(Training { kept, ..training }, jobs)
}

fn describing() -> Ui {
    let mut training = without_texts(mira(12));
    training.pictures[0].text = "standing on a bridge, arms spread".into();
    let mut ui = opened(training, vec![]);
    let spec = enqueued(ui.send(Message::Generate)).remove(0);
    ui.event(Event::Job(job(5, JobStatus::Running, spec)));
    ui.event(progress(5, "Describe pictures", Some((4, 11))));
    ui
}

fn missing(mut ui: Ui, model: &str) -> Ui {
    ui.event(Event::Model { id: model.into(), state: ModelState::Missing });
    ui
}

fn list() -> Ui {
    let named = |id, name: &str, training: Training| {
        let mut training = Training { id, name: name.into(), ..training };
        training.pictures.rotate_left(id as usize % 4);
        training
    };
    let running = named(6, "Old delivery van", mira(12));
    let paused = named(5, "Captain Orlo", learned(mira(12), 50, 300));
    let ready = named(4, "Paper cut landscapes", learned(mira(12), 40, 600));
    let kept =
        Kept { stage: Stage { run: 30, step: 600 }, file: "low-poly-props.safetensors".into() };
    let kept = Training { kept: vec![kept], ..named(3, "Mira", learned(mira(12), 30, 600)) };
    let trainings = vec![
        running,
        paused,
        ready,
        kept,
        named(2, "A LoRA with a really long name that hardly fits", mira(4)),
    ];
    let status = [
        (6, 60, JobStatus::Running),
        (5, 50, JobStatus::Cancelled),
        (4, 40, JobStatus::Succeeded),
        (3, 30, JobStatus::Succeeded),
    ];
    let jobs = status.map(|(id, run_id, status)| {
        let training = trainings.iter().find(|training| training.id == id).unwrap();
        Job { id: run_id, ..run(training, status) }
    });
    let mut ui = own(trainings, jobs.into());
    ui.state.training.news.insert(4);
    ui
}

/// Built one after the other, because their pictures take a moment.
pub fn screens() -> Vec<(&'static str, fn() -> Ui)> {
    vec![
        ("lora-01-none", || own(vec![], vec![])),
        ("lora-02-list", list),
        ("lora-03-new", || after(own(vec![], vec![]), vec![Edit::New])),
        ("lora-04-pictures", || at(opened(mira(12), vec![]), Step::Pictures)),
        ("lora-05-pictures-with-problems", || {
            let mut training = mira(6);
            training.pictures[2].size = (420, 640);
            let mut ui = at(opened(training, vec![]), Step::Pictures);
            let read = |file: &PathBuf| match file.to_str().unwrap() {
                "1" => Err("holiday-film.mov is not a picture that localpipe can read. Use a \
                            PNG, JPEG or WebP file."
                    .into()),
                "2" => Err("Screenshots is a folder. Choose the pictures that are in it.".into()),
                "3" => Ok(Found { file: mira(12).pictures[0].file.clone(), ..found(file)? }),
                _ => Ok(Found { file: mira(12).pictures[8].file.clone(), ..found(file)? }),
            };
            ui.import(read, vec!["1", "2", "3", "4"]);
            ui
        }),
        ("lora-06-texts-empty", || opened(without_texts(mira(12)), vec![])),
        ("lora-07-texts-no-model", || {
            missing(opened(without_texts(mira(12)), vec![]), "qwen3-vl-8b-int8")
        }),
        ("lora-08-texts-working", describing),
        ("lora-09-texts-done", || at(opened(mira(12), vec![]), Step::Texts)),
        ("lora-10-train-ready", || opened(mira(12), vec![])),
        ("lora-11-train-advanced", || {
            let settings = TrainingSettings { steps: 1200, rank: 32, ..TrainingSettings::THOROUGH };
            after(opened(mira(12), vec![]), vec![Edit::Settings(settings), Edit::ToggleAdvanced])
        }),
        ("lora-12-train-no-model", || missing(opened(mira(12), vec![]), "z-image-base-int8")),
        ("lora-13-train-not-ready", || at(opened(without_texts(mira(12)), vec![]), Step::Train)),
        ("lora-14-train-loading", || {
            let training = mira(12);
            let job = run(&training, JobStatus::Running);
            let mut ui = opened(training, vec![job]);
            ui.event(progress(RUN, "Load image model", None));
            ui
        }),
        ("lora-15-train-running", training),
        ("lora-16-train-running-queue", || {
            let mut ui = training();
            ui.send(Message::ToggleQueue);
            ui
        }),
        ("lora-17-train-paused", || stopped(JobStatus::Cancelled)),
        ("lora-18-train-paused-changed", || {
            let more = Edit::Settings(TrainingSettings::THOROUGH);
            after(stopped(JobStatus::Interrupted), vec![more])
        }),
        ("lora-19-train-failed", || stopped(JobStatus::Failed)),
        ("lora-20-train-done", || at(finished(), Step::Train)),
        ("lora-21-train-waiting", || {
            let training = mira(12);
            let mut other = job(3, JobStatus::Running, spec("A hill", (1024, 1024), 3));
            other.id = 3;
            let waits = run(&training, JobStatus::Queued);
            opened(training, vec![other, waits])
        }),
        ("lora-22-compare-first", || testing(1)),
        ("lora-23-compare-some", || testing(5)),
        ("lora-24-compare-all", finished),
        ("lora-25-compare-prompts", || {
            after(finished(), vec![Edit::TogglePrompts, Edit::AddPrompt])
        }),
        ("lora-26-compare-large", || after(finished(), vec![Edit::Large(Some(RUN + 1))])),
        ("lora-27-compare-kept", kept),
        ("lora-28-compare-two", || after(finished(), vec![Edit::Compare(RUN + 1)])),
        ("lora-29-compare-runs", || {
            let training = learned(learned(mira(12), 40, 600), RUN, 600);
            let first = run(&training, JobStatus::Succeeded);
            let first = Job { id: 40, created_at: NOW - 90_000, ..first };
            let mut jobs = vec![first, run(&training, JobStatus::Succeeded)];
            jobs.extend(tested(&training, usize::MAX));
            let mut ui = opened(training, jobs);
            ui.send(Message::OpenMenu(Menu::TrainingRun));
            ui
        }),
        ("lora-30-delete", || {
            let mut ui = training();
            ui.send(Message::Open(Dialog::DeleteTraining(MIRA)));
            ui
        }),
        ("lora-31-write-again", || {
            let mut ui = at(opened(mira(12), vec![]), Step::Texts);
            ui.send(Message::Open(Dialog::DescribeAgain));
            ui
        }),
        ("lora-32-from-library", || {
            let mut ui = list();
            let pictures = (200..206).map(|id| (id, spec("Rolling hills", (1024, 1024), id)));
            for (id, spec) in pictures {
                ui.event(Event::Job(job(id, JobStatus::Succeeded, spec)));
            }
            ui.send(Message::Go(Page::Library));
            for id in 200..203 {
                ui.send(Message::Library(library::Message::Mark(id)));
            }
            ui
        }),
        ("lora-33-for-which", || {
            let mut ui = list();
            let pictures = (200..206).map(|id| (id, spec("Rolling hills", (1024, 1024), id)));
            for (id, spec) in pictures {
                ui.event(Event::Job(job(id, JobStatus::Succeeded, spec)));
            }
            ui.send(Message::UseForTraining(vec![200, 201, 202]));
            ui
        }),
        ("lora-34-create-waits", || {
            let mut ui = training();
            ui.send(Message::Go(Page::Create));
            ui
        }),
        ("lora-35-news", || {
            let mut ui = list();
            ui.send(Message::Go(Page::Create));
            ui
        }),
    ]
}
