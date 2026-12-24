//! Making a LoRA from the user's own pictures: the list of all of them, and one with its four steps
//! on the left, as on the 3D page.

use iced::widget::{column, container, responsive, row};
use iced::{Alignment, Element, Fill};
use lp_core::JobStatus;
use lp_core::api::EngineState;
use lp_core::training::{DESCRIBE, FEWEST_PICTURES};
use lucide_icons::Icon;

use super::create::{COMPACT_BELOW, Fit};
use super::steps::{self, Header};
use super::{download, line, list_id, upright_line};
use crate::format;
use crate::state::training::{Blocked, Main, Message as Edit, Open, Step};
use crate::state::{Dialog, List, Message, State};
use crate::theme::{color, space};
use crate::widgets::{Kind, action, field, icon_button, note, scroll};

mod compare;
mod list;
mod pictures;
mod run;
mod texts;

pub use list::{choose, list, new_button};

pub fn view<'a>(state: &'a State, open: &'a Open) -> Element<'a, Message> {
    responsive(move |area| {
        let width = if area.width < 1000.0 { 328.0 } else { 348.0 };
        let fit = Fit { compact: area.height < COMPACT_BELOW };
        let stage = match open.step {
            Step::Pictures => pictures::stage(state, open),
            Step::Texts => texts::stage(state, open),
            Step::Train => run::stage(state, open),
            Step::Compare => compare::stage(state, open),
        };
        row![container(panel(state, open, fit)).width(width).height(Fill), upright_line(), stage]
            .into()
    })
    .into()
}

fn edit(message: Edit) -> Message {
    Message::Training(message)
}

fn panel<'a>(state: &'a State, open: &'a Open, fit: Fit) -> Element<'a, Message> {
    let back = icon_button(Kind::Ghost, Icon::ArrowLeft, "All your LoRAs", Some(edit(Edit::Close)));
    let name = field("Name", &open.now.name, |name| edit(Edit::Name(name)));
    let id = open.now.id;
    let delete = (id != 0).then_some(Message::Open(Dialog::DeleteTraining(id)));
    let delete = icon_button(Kind::Ghost, Icon::Trash2, "Delete this training", delete);
    let heading = row![back, name, delete].spacing(space::S).align_y(Alignment::Center);
    let heading = container(heading).center_y(52).padding([0.0, space::L]);
    let steps = Step::ALL.map(|step| one_step(state, open, step, fit));
    let steps = scroll(column(steps)).id(list_id(List::TrainingSteps)).height(Fill);
    column![heading, line(), steps, line(), footer(state, open, fit)].into()
}

fn one_step<'a>(state: &'a State, open: &'a Open, step: Step, fit: Fit) -> Element<'a, Message> {
    let is_open = open.step == step;
    let run = state.newest_run(open.now.id);
    let is_active = |status: JobStatus| !status.is_finished();
    let header = steps::header(Header {
        number: step as usize + 1,
        name: match step {
            Step::Pictures => "Pictures",
            Step::Texts => "Descriptions",
            Step::Train => "Training",
            Step::Compare => "Compare and keep",
        },
        summary: summary(state, open, step),
        is_open,
        reached: state.training_reached(step),
        done: match step {
            Step::Pictures => open.now.pictures.len() >= FEWEST_PICTURES,
            Step::Texts => open.now.unready().is_none(),
            Step::Train => run.is_some_and(|run| run.status == JobStatus::Succeeded),
            Step::Compare => open.now.kept.iter().any(|it| state.kept_file(it.stage).is_some()),
        },
        working: match step {
            Step::Pictures => open.import.is_busy(),
            Step::Texts => state.describing(open.now.id).is_some(),
            Step::Train => run.is_some_and(|run| is_active(run.status)),
            Step::Compare => false,
        },
        open: edit(Edit::Show(step)),
    });
    let content = is_open.then(|| match step {
        Step::Pictures => pictures::view(open),
        Step::Texts => texts::view(state, open),
        Step::Train => run::view(state, open, fit),
        Step::Compare => compare::view(state, open),
    });
    steps::step(header, content)
}

fn summary(state: &State, open: &Open, step: Step) -> String {
    let pictures = &open.now.pictures;
    if !state.training_reached(step) {
        let needs = match step {
            Step::Pictures => "",
            Step::Texts => "Needs pictures",
            Step::Train => "Needs 5 pictures",
            Step::Compare => "Needs step 3",
        };
        return needs.into();
    }
    match step {
        Step::Pictures if pictures.is_empty() => String::new(),
        Step::Pictures if pictures.len() == 1 => "1 picture".into(),
        Step::Pictures => format!("{} pictures", pictures.len()),
        Step::Texts => match pictures.iter().filter(|p| p.text.trim().is_empty()).count() {
            0 => open.now.trigger.trim().to_owned(),
            empty => format!("{empty} missing"),
        },
        Step::Train => match state.newest_run(open.now.id) {
            Some(job) if job.status == JobStatus::Succeeded => {
                format!("{} steps", crate::state::training::trained_with(job).steps)
            }
            Some(job) => match state.run_steps(job) {
                Some((step, of)) => format!("Paused at {step} of {of}"),
                None => "Paused".into(),
            },
            None => String::new(),
        },
        Step::Compare if open.now.kept.iter().any(|it| state.kept_file(it.stage).is_some()) => {
            "Kept".into()
        }
        Step::Compare => String::new(),
    }
}

// --- The main button ---

fn footer<'a>(state: &'a State, open: &'a Open, fit: Fit) -> Element<'a, Message> {
    let Some((main, blocked)) = state.training_main() else { return column![].into() };
    let (label, symbol) = match main {
        Main::Show(Step::Texts) => ("Next: Descriptions".into(), Icon::ArrowRight),
        Main::Show(Step::Compare) => ("Next: Compare".into(), Icon::ArrowRight),
        Main::Show(_) => ("Next: Training".into(), Icon::ArrowRight),
        Main::Describe(1) => ("Describe 1 picture".into(), Icon::WandSparkles),
        Main::Describe(count) if count == open.now.pictures.len() => {
            ("Describe all pictures".into(), Icon::WandSparkles)
        }
        Main::Describe(count) => (format!("Describe {count} pictures"), Icon::WandSparkles),
        Main::Start => ("Start training".into(), Icon::GraduationCap),
        Main::Pause(_) => ("Pause".into(), Icon::Pause),
        Main::GoOn(_) => ("Go on".into(), Icon::Play),
        Main::Test => ("Make test pictures".into(), Icon::WandSparkles),
        Main::Keep(_) => ("Keep this one".into(), Icon::Check),
        Main::Use(_) => ("Use it".into(), Icon::WandSparkles),
    };
    let (kind, message) = match main {
        Main::Pause(run) => (Kind::Secondary, edit(Edit::Pause(run))),
        _ => (Kind::Primary, edit(Edit::Next)),
    };
    let help = match blocked {
        Some(Blocked::Models(workflow)) => Some(models(state, workflow)),
        _ => None,
    };
    let button = action(kind, label, blocked.is_none().then_some(message)).icon(symbol);
    steps::footer(button, help, hint(state, open, main, blocked), fit)
}

fn models<'a>(state: &'a State, workflow: &'static str) -> Element<'a, Message> {
    let card = download::needed(state, &state.models_of_training(workflow));
    let by_hand = (workflow == DESCRIBE).then(|| {
        let text = "You can also write the descriptions yourself. Then you do not need it.";
        note(Icon::Info, color::TEXT_SOFT, text)
    });
    column![card, by_hand].spacing(space::S).into()
}

/// Why the main button cannot be pressed, or what to expect from it.
fn hint(state: &State, open: &Open, main: Main, blocked: Option<Blocked>) -> String {
    let count = |count: usize, what: &str| match count {
        1 => format!("1 {what} has"),
        count => format!("{count} {what}s have"),
    };
    let text = match blocked {
        Some(Blocked::Importing) => "The pictures are being added",
        Some(Blocked::Pictures(FEWEST_PICTURES)) => {
            return format!("At least {FEWEST_PICTURES} pictures are needed");
        }
        Some(Blocked::Pictures(1)) => "One more picture is needed",
        Some(Blocked::Pictures(missing)) => return format!("{missing} more pictures are needed"),
        Some(Blocked::Trigger) => "Enter a trigger word first",
        Some(Blocked::Texts(missing)) => {
            return format!("{} no description yet", count(missing, "picture"));
        }
        Some(Blocked::Models(_)) => "",
        Some(Blocked::Describing) => "The descriptions are being written",
        Some(Blocked::Saving) => "One moment",
        Some(Blocked::Testing) => "The first test pictures are being made",
        Some(Blocked::NothingChosen) => "Click a picture first. Then keep the version you like",
        Some(Blocked::Keeping) => "It is being copied to your LoRAs",
        None => return expect(state, open, main),
    };
    text.into()
}

fn expect(state: &State, open: &Open, main: Main) -> String {
    let stopped = matches!(state.engine, EngineState::Stopped | EngineState::Failed { .. });
    let begin = |time: String| {
        let engine = if stopped { ". Also starts the engine" } else { "" };
        // The first letter begins a sentence here.
        format!("A{}{engine}", &time[1..])
    };
    let text = match main {
        Main::Show(_) => "Ctrl + Enter",
        Main::Describe(_) => "You can change every text afterwards",
        Main::Start => return begin(format::about(open.now.settings.seconds())),
        Main::Pause(_) => "Nothing is lost. It goes on from there",
        Main::GoOn(run) => match state.jobs.get(run) {
            Some(job) if state.run_steps(job).is_some() => {
                return format!("Goes on where it was, {}", state.run_time_left(job));
            }
            _ => "Ctrl + Enter",
        },
        Main::Test => "Takes a few minutes",
        Main::Keep(_) => "Copies this version to your LoRAs",
        Main::Use(_) => "Opens Create with this LoRA and its trigger word",
    };
    text.into()
}
