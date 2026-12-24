//! Step 3: how thoroughly to learn, and how far it is.

use iced::widget::{Space, column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::api::{Command, EngineState};
use lp_core::training::{RANKS, SIZES, STEPS, TrainingSettings};
use lp_core::{Job, JobStatus};
use lucide_icons::Icon;

use super::edit;
use crate::format;
use crate::state::training::{Blocked, Main, Message as Edit, Open, RATES, Step};
use crate::state::{Message, State};
use crate::theme::{self, color, space};
use crate::view::create::canvas::centred;
use crate::view::create::{Fit, section};
use crate::view::steps;
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, busy_bar, caption, disclosure, field, gap, icon, level, message, note,
    progress, segmented, slide, soft, spinner, tile,
};

/// Room for the progress in the middle of the page.
const WIDTH: f32 = 420.0;

pub fn view<'a>(state: &'a State, open: &'a Open, fit: Fit) -> Element<'a, Message> {
    let settings = &open.now.settings;
    let is_like = |other: &TrainingSettings| {
        TrainingSettings { seed: settings.seed, ..other.clone() } == *settings
    };
    let ways = [
        ("Normal", "Good for most things", TrainingSettings::NORMAL),
        ("Thorough", "Learns finer detail", TrainingSettings::THOROUGH),
    ]
    .map(|(name, about, choice)| {
        let time = format::about(choice.seconds());
        let is_chosen = is_like(&choice);
        let choice = TrainingSettings { seed: settings.seed, ..choice };
        way(name, about, time, is_chosen, edit(Edit::Settings(choice)))
    });
    let is_own = !is_like(&TrainingSettings::NORMAL) && !is_like(&TrainingSettings::THOROUGH);
    let own = is_own.then(|| {
        let text = format!("Your own settings: {}.", format::about(settings.seconds()));
        note(Icon::SlidersHorizontal, color::TEXT_SOFT, text)
    });
    let ways = column![column(ways).spacing(space::S), own].spacing(space::S);

    let run = state.newest_run(open.now.id);
    let changed = run.filter(|run| state.has_changed_since(run)).and_then(|run| {
        Some(match run.status {
            JobStatus::Succeeded => return None,
            JobStatus::Queued | JobStatus::Running => {
                "What you change now counts for the next training. This one keeps what it began \
                 with."
            }
            _ => {
                "You have changed something since it was paused. It goes on with what it began \
                 with. To use the changes, start a new training."
            }
        })
    });
    let changed = changed.map(|text| note(Icon::Info, color::TEXT_SOFT, text));
    column![
        ways,
        changed,
        run.and_then(|run| another(state, run)),
        disclosure("Advanced", open.advanced, edit(Edit::ToggleAdvanced)),
        open.advanced.then(|| advanced(open)),
    ]
    .spacing(fit.pick(space::L, space::M))
    .into()
}

fn way<'a>(
    name: &'a str,
    about: &'a str,
    time: String,
    selected: bool,
    message: Message,
) -> Element<'a, Message> {
    let shade = if selected { color::TEXT } else { color::TEXT_SOFT };
    let first = row![body(name).color(shade), gap(), caption(time)].align_y(Alignment::Center);
    let content = container(column![first, caption(about)].spacing(2)).padding(space::M);
    let tile = tile(content, selected, message.clone()).width(Fill);
    Focus::press(tile, Some(message)).into()
}

/// A new run from the beginning, where the main button does something else.
fn another<'a>(state: &State, run: &Job) -> Option<Element<'a, Message>> {
    let is_main = matches!(state.training_main(), Some((Main::Start, _)));
    if !run.status.is_finished() || is_main {
        return None;
    }
    let ready = state.training.open.as_ref().is_some_and(|open| open.now.unready().is_none());
    let label = match run.status {
        JobStatus::Succeeded => "Train once more",
        _ => "Start a new training",
    };
    let start = action(Kind::Secondary, label, ready.then_some(edit(Edit::Start)));
    Some(start.icon(Icon::RotateCcw).wide().height(32.0).into())
}

fn advanced<'a>(open: &'a Open) -> Element<'a, Message> {
    let settings = &open.now.settings;
    let with = |change: &dyn Fn(&mut TrainingSettings)| {
        let mut settings = settings.clone();
        change(&mut settings);
        edit(Edit::Settings(settings))
    };
    let number = |numbers: &[u32], now: u32, set: fn(&mut TrainingSettings, u32)| {
        let choices: Vec<_> = numbers
            .iter()
            .map(|value| (None, name_of(*value), now == *value, with(&|it| set(it, *value))))
            .collect();
        segmented(choices, true)
    };
    let sizes = number(&SIZES, settings.size, |it, size| it.size = size);
    let ranks = number(&RANKS, settings.rank, |it, rank| it.rank = rank);

    let range = *STEPS.start() as i32..=*STEPS.end() as i32;
    let own = settings.clone();
    let steps = slide(range, settings.steps as i32, 50, move |steps| {
        edit(Edit::Settings(TrainingSettings { steps: steps.unsigned_abs(), ..own.clone() }))
    });

    let distance = |rate: &f64| (rate - settings.learning_rate).abs();
    let nearest =
        (0..RATES.len()).min_by(|a, b| distance(&RATES[*a]).total_cmp(&distance(&RATES[*b])));
    let own = settings.clone();
    let rate = slide(0..=RATES.len() as i32 - 1, nearest.unwrap_or(0) as i32, 1, move |index| {
        let learning_rate = RATES.get(index as usize).copied().unwrap_or(own.learning_rate);
        edit(Edit::Settings(TrainingSettings { learning_rate, ..own.clone() }))
    });

    let seed = field("Number", &open.seed, |text| edit(Edit::Seed(text)));
    let setting = |name, value: Option<String>, control: Element<'a, Message>, tip: &'a str| {
        section(name, value, column![control, caption(tip)].spacing(space::XS + 2.0))
    };
    column![
        setting(
            "Picture size",
            Some("pixels".into()),
            sizes,
            "Larger pictures show finer detail, but every step takes longer.",
        ),
        setting(
            "Steps",
            Some(settings.steps.to_string()),
            steps.into(),
            "How long it learns. With too many, every new picture looks like one of yours.",
        ),
        setting(
            "Rank",
            None,
            ranks,
            "How much the LoRA can remember. 16 is enough for almost everything.",
        ),
        setting(
            "Learning rate",
            Some(settings.learning_rate.to_string()),
            rate.into(),
            "How much it changes with every step. If it is too high, pictures fall apart.",
        ),
        setting("Seed", None, seed.into(), "The same number gives the same LoRA again."),
    ]
    .spacing(space::L)
    .into()
}

fn name_of(number: u32) -> &'static str {
    match number {
        8 => "8",
        16 => "16",
        32 => "32",
        64 => "64",
        512 => "512",
        768 => "768",
        _ => "1024",
    }
}

// --- The stage ---

pub fn stage<'a>(state: &'a State, open: &'a Open) -> Element<'a, Message> {
    let content = match state.newest_run(open.now.id) {
        Some(job) => match job.status {
            JobStatus::Queued => queued(state),
            JobStatus::Running => running(state, job),
            JobStatus::Succeeded => finished(open, job),
            JobStatus::Failed => stopped(state, job),
            JobStatus::Cancelled | JobStatus::Interrupted => paused(state, job),
        },
        None => ready(state, open),
    };
    container(centred(content)).width(Fill).height(Fill).style(theme::fill(color::CANVAS)).into()
}

type Column<'a> = iced::widget::Column<'a, Message>;

/// What everyone should know before and while it runs.
fn good_to_know<'a>() -> Element<'a, Message> {
    let notes = column![
        note(
            Icon::Clock,
            color::TEXT_SOFT,
            "Everything else in the queue, also new pictures, waits until the training is \
             finished or paused.",
        ),
        note(
            Icon::Power,
            color::TEXT_SOFT,
            "You can close localpipe at any time. Next time, press \"Go on\", and it continues \
             from the last saved state.",
        ),
    ];
    let notes = container(notes.spacing(space::M)).padding(space::M).style(theme::hint);
    container(notes.width(Fill)).padding(iced::Padding::ZERO.top(space::L)).into()
}

fn ready<'a>(state: &State, open: &Open) -> Column<'a> {
    let settings = &open.now.settings;
    let facts = format!(
        "{} pictures, {} steps, {}",
        open.now.pictures.len(),
        settings.steps,
        format::about(settings.seconds())
    );
    let blocked = state.training_main().and_then(|(_, blocked)| blocked);
    let unready = match blocked {
        Some(Blocked::Pictures(_)) => Some((Step::Pictures, "There are not enough pictures.")),
        Some(Blocked::Texts(_)) => Some((Step::Texts, "Some pictures have no description yet.")),
        Some(Blocked::Trigger) => Some((Step::Texts, "The trigger word is missing.")),
        Some(Blocked::Describing) => {
            Some((Step::Texts, "The descriptions are being written right now."))
        }
        _ => None,
    };
    let symbol = icon(Icon::GraduationCap, 36.0).color(color::TEXT_MUTED).into();
    if let Some((step, reason)) = unready {
        let go = action(Kind::Secondary, "Go there", Some(edit(Edit::Show(step))));
        return message(symbol, "Not ready yet", reason)
            .push(Space::new().height(space::S))
            .push(go.icon(Icon::ArrowLeft));
    }
    message(symbol, "Ready to train", facts).push(good_to_know())
}

fn queued<'a>(state: &State) -> Column<'a> {
    let text = if state.engine == EngineState::Ready && state.jobs.running().next().is_none() {
        "It starts in a moment."
    } else {
        steps::waiting(state)
    };
    let symbol = spinner(28.0, color::TEXT_SOFT);
    let stopped = matches!(state.engine, EngineState::Stopped | EngineState::Failed { .. });
    let start = stopped.then(|| {
        let start = Some(Message::Send(Command::StartEngine));
        action(Kind::Secondary, "Start engine", start).icon(Icon::Play)
    });
    message(symbol, "Waiting", text).push(start).push(good_to_know())
}

fn running<'a>(state: &'a State, job: &'a Job) -> Column<'a> {
    let now = state.progress_of(job);
    // Before the first step, models are loaded and the pictures are read.
    let counts = now
        .and_then(|now| now.step)
        .filter(|(_, of)| Some(*of) == state.run_steps(job).map(|(_, of)| of));
    let bar: Element<_> = match counts {
        Some((step, of)) => {
            let numbers =
                row![body(format!("Step {step} of {of}")), gap(), soft(state.run_time_left(job)),];
            column![progress(step as f32 / of.max(1) as f32), numbers].spacing(space::M).into()
        }
        None => {
            let stage = now.map_or("Preparing", |now| &now.stage);
            let numbers = row![body(stage), gap(), soft(state.run_time_left(job))];
            column![busy_bar(), numbers].spacing(space::M).into()
        }
    };
    let elapsed = state.elapsed(job).map(format::duration);
    let elapsed = elapsed.map(|time| caption(format!("Running for {time}")));
    let bar = container(bar).padding(iced::Padding::ZERO.top(space::M)).max_width(WIDTH);
    let symbol = spinner(32.0, color::ACCENT);
    message(symbol, "It is learning", "Get a coffee. You are told when it is done.")
        .push(bar)
        .push(elapsed)
        .push(good_to_know())
}

/// How far a run came that does not go on by itself.
fn reached<'a>(state: &State, job: &Job) -> Option<Element<'a, Message>> {
    let (step, of) = state.run_steps(job)?;
    let bar = level(step as f32 / of.max(1) as f32, color::TEXT_MUTED);
    let text = row![body(format!("Step {step} of {of}")), gap(), soft(state.run_time_left(job))];
    let content = column![bar, text].spacing(space::M);
    let content = container(content).padding(iced::Padding::ZERO.top(space::M));
    Some(content.max_width(WIDTH).into())
}

fn paused<'a>(state: &State, job: &Job) -> Column<'a> {
    let symbol = icon(Icon::Pause, 32.0).color(color::TEXT_SOFT).into();
    let text = "Other pictures can be made now. The training goes on from the last saved state.";
    message(symbol, "Paused", text).push(reached(state, job))
}

fn stopped<'a>(state: &'a State, job: &'a Job) -> Column<'a> {
    let symbol = icon(Icon::CircleAlert, 32.0).color(color::DANGER).into();
    let text = job.error.as_ref().map_or("It was not finished.", |error| &error.message);
    message(symbol, "The training has stopped", text)
        .push(reached(state, job))
        .push(caption("What it has learned so far is not lost."))
}

fn finished<'a>(open: &Open, job: &Job) -> Column<'a> {
    let versions = open.now.stages.iter().filter(|stage| stage.run == job.id).count();
    let text = format!(
        "{versions} versions were saved on the way. Compare what they can do and keep the best one."
    );
    let symbol = icon(Icon::CircleCheck, 36.0).color(color::ACCENT).into();
    message(symbol, "Trained", text)
}
