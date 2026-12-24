//! The panel along the bottom of every page.

use iced::widget::{Space, button, column, container, row};
use iced::{Alignment, Color, Element, Fill, Length, border};
use lp_core::api::Command;
use lp_core::training::is_run;
use lp_core::{Job, JobError, JobStatus};
use lucide_icons::Icon;

use super::{line, working};
use crate::format;
use crate::state::actions::{Action, On};
use crate::state::made::{is_kept, is_result};
use crate::state::materials::item::Item;
use crate::state::studio::asset::Asset;
use crate::state::training::Message as Edit;
use crate::state::{LISTED_JOBS, Message, Page, State, summary};
use crate::theme::{self, color, radius, size, space};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, caption, cover, elide, gap, icon, icon_button, log, message, scroll, soft,
    spinner,
};

const HEADER_HEIGHT: f32 = 44.0;
const LIST_HEIGHT: f32 = 236.0;
const THUMBNAIL: f32 = 40.0;
const SYMBOL_WIDTH: f32 = 20.0;

pub fn view(state: &State) -> Element<'_, Message> {
    let list = state.queue_open.then(|| column![line(), list(state)]);
    let panel = column![line(), header(state), list];
    container(panel).style(theme::fill(color::PANEL)).into()
}

fn header(state: &State) -> Element<'_, Message> {
    let running = state.jobs.running().count();
    let waiting = state.jobs.waiting();
    let failed = state.jobs.finished().filter(|job| job.status == JobStatus::Failed).count();

    let chevron = if state.queue_open { Icon::ChevronDown } else { Icon::ChevronUp };
    let active = match (running, waiting) {
        (0, 0) => (failed == 0).then(|| "Nothing to do".to_owned()),
        (0, waiting) => Some(format!("{waiting} waiting")),
        (running, 0) => Some(format!("{running} running")),
        (running, waiting) => Some(format!("{running} running, {waiting} waiting")),
    };
    let counts = row![
        icon(chevron, size::ICON),
        body("Queue"),
        active.map(soft),
        (failed > 0).then(|| soft(format!("{failed} failed")).color(color::DANGER)),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);

    // Tells what is going on where neither the list nor the canvas does.
    let on_page = match state.page {
        Page::Create => state.shown_job().map(|job| job.id),
        Page::Studio => state.studio_progress().map(|job| job.id),
        Page::Materials => state.material_progress().map(|job| job.id),
        Page::Addons => state.training_progress_on_page().map(|job| job.id),
        _ => None,
    };
    let hidden = |job: &&Job| !state.queue_open && Some(job.id) != on_page;
    let activity = state.jobs.running().filter(hidden).map(|job| {
        let now = state.progress_of(job);
        let stage = soft(now.map_or("Preparing", |now| &now.stage));
        row![stage, container(working::bar(now)).width(120)]
            .spacing(space::M)
            .align_y(Alignment::Center)
            .into()
    });

    let content = row![counts, gap(), row(activity).spacing(space::XL)].align_y(Alignment::Center);
    let toggle = button(container(content).center_y(Fill))
        .width(Fill)
        .height(HEADER_HEIGHT)
        .padding([0.0, space::L])
        .on_press(Message::ToggleQueue)
        .style(|_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = if hovered { color::CARD } else { Color::TRANSPARENT };
            button::Style {
                background: Some(background.into()),
                text_color: color::TEXT,
                ..Default::default()
            }
        });
    let clear = (state.queue_open && state.jobs.finished().next().is_some()).then(|| {
        let clear = Some(Message::Send(Command::ClearFinished));
        container(action(Kind::Ghost, "Clear finished", clear).height(32.0))
            .padding([0.0, space::S])
    });
    let toggle = Focus::press(toggle, Some(Message::ToggleQueue)).radius(0.0);
    row![toggle, clear].align_y(Alignment::Center).into()
}

fn list(state: &State) -> Element<'_, Message> {
    let total = state.jobs.queue().count();
    if total == 0 {
        let content = message(
            icon(Icon::ListOrdered, 28.0).color(color::TEXT_MUTED).into(),
            "The queue is empty",
            "Everything you make is listed here while it waits, runs and finishes.",
        );
        return container(content).center_x(Fill).center_y(LIST_HEIGHT).into();
    }
    let rows = state.jobs.queue().take(LISTED_JOBS).map(|job| entry(state, job));
    let hidden = total.saturating_sub(LISTED_JOBS);
    let more = (hidden > 0).then(|| {
        container(caption(format!("{hidden} older jobs are not shown"))).padding(space::S)
    });
    let rows = column(rows).push(more).spacing(space::XS).padding(space::S);
    scroll(rows).height(LIST_HEIGHT).into()
}

fn entry<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    let still = |symbol, color| Element::from(icon(symbol, size::ICON).color(color));
    let behind_training = job.status == JobStatus::Queued && state.running_training().is_some();
    let (symbol, status) = match job.status {
        JobStatus::Queued if behind_training => {
            (still(Icon::Clock, color::TEXT_MUTED), "Waits for the training")
        }
        JobStatus::Queued => (still(Icon::Clock, color::TEXT_MUTED), "Waiting"),
        JobStatus::Running => (spinner(size::ICON, color::ACCENT), "Running"),
        JobStatus::Succeeded => (still(Icon::Check, color::TEXT_SOFT), "Finished"),
        JobStatus::Failed => (still(Icon::CircleAlert, color::DANGER), "Failed"),
        JobStatus::Cancelled | JobStatus::Interrupted if is_run(job) => {
            (still(Icon::Pause, color::TEXT_SOFT), "Paused")
        }
        JobStatus::Cancelled => (still(Icon::Ban, color::TEXT_MUTED), "Cancelled"),
        JobStatus::Interrupted => (still(Icon::Ban, color::TEXT_MUTED), "Interrupted"),
    };

    let mut facts = summary(job);
    if is_run(job) && job.status == JobStatus::Running {
        facts.push_str(&format!(" · {}", state.run_time_left(job)));
    }
    if job.spec.low_memory {
        facts.push_str(" · less memory");
    }
    if let Some(agent) = &job.spec.agent {
        facts.push_str(&format!(" · for {}", format::plain(agent, 24)));
    }
    let name = column![
        elide(state.name_of(job), size::BODY, color::TEXT),
        elide(facts, size::CAPTION, color::TEXT_MUTED),
    ]
    .spacing(2)
    .width(Fill);

    let status: Element<_> = match state.progress_of(job) {
        None => {
            let way_out = behind_training.then(|| caption("Pause it to go first"));
            column![soft(status), way_out].spacing(2).into()
        }
        Some(now) => {
            let steps = now.step.map(|(step, of)| caption(format!("{step} of {of}")));
            let stage = row![soft(&now.stage), gap(), steps].align_y(Alignment::Center);
            column![stage, working::bar(Some(now))].spacing(space::XS).into()
        }
    };
    let duration = state.elapsed(job).map_or(String::new(), format::duration);

    let content = row![
        container(symbol).center_x(SYMBOL_WIDTH),
        thumbnail(state, job),
        name,
        container(status).width(168),
        container(caption(duration)).align_right(80),
        container(buttons(job)).align_right(96),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);

    let failure = job.error.as_ref().map(|error| failure(state, job, error));
    let failed = failure.is_some();
    container(column![content, failure].spacing(space::S))
        .padding(space::S)
        .width(Fill)
        .style(move |_| {
            let background = if failed { color::CARD } else { Color::TRANSPARENT };
            container::Style::default().background(background).border(border::rounded(radius::M))
        })
        .into()
}

fn buttons<'a>(job: &Job) -> Element<'a, Message> {
    let button = |symbol, help, message| icon_button(Kind::Ghost, symbol, help, Some(message));
    if is_run(job) {
        return run_buttons(job);
    }
    if !job.status.is_finished() {
        return button(Icon::X, "Cancel", Message::Send(Command::Cancel(job.id)));
    }
    let succeeded = job.status == JobStatus::Succeeded;
    let open = Message::Act(On { action: Action::OpenFolder, job: job.id });
    let again = Message::Send(Command::Retry { job: job.id, low_memory: false });
    let remove = Message::Send(Command::Remove(job.id));
    row![
        is_kept(job).then(|| button(Icon::FolderOpen, "Open folder", open)),
        // Repeating a finished job would give the same image and drop its entry.
        (!succeeded).then(|| button(Icon::RotateCcw, "Try again", again)),
        button(Icon::ListX, "Remove from the list. The result stays in the library.", remove),
    ]
    .into()
}

/// A training that is stopped can always go on.
fn run_buttons<'a>(job: &Job) -> Element<'a, Message> {
    let button = |symbol, help, message| icon_button(Kind::Ghost, symbol, help, Some(message));
    if !job.status.is_finished() {
        let help = "Pause. It goes on later from where it was.";
        return button(Icon::Pause, help, Message::Training(Edit::Pause(job.id)));
    }
    let go_on = Message::Training(Edit::GoOn(job.id));
    let remove = Message::Send(Command::Remove(job.id));
    row![
        (job.status != JobStatus::Succeeded).then(|| button(Icon::Play, "Go on", go_on)),
        button(Icon::ListX, "Remove from the list. It stays on the LoRAs page.", remove),
    ]
    .into()
}

fn failure<'a>(state: &'a State, job: &'a Job, error: &'a JobError) -> Element<'a, Message> {
    let open = state.details.contains(&job.id);
    let less_memory = working::needs_less_memory(job)
        .map(|(label, retry)| action(Kind::Secondary, label, Some(retry)).height(32.0));
    let toggle = error.detail.as_ref().map(|_| {
        let label = if open { "Hide details" } else { "Show details" };
        action(Kind::Ghost, label, Some(Message::ToggleDetail(job.id))).height(32.0)
    });
    let detail = error.detail.as_ref().filter(|_| open).map(|detail| {
        let copy = Message::Copy(format!("{}\n\n{detail}", error.message));
        log(detail, Length::Shrink, copy)
    });
    let text = row![soft(&error.message).width(Fill), less_memory, toggle]
        .spacing(space::S)
        .align_y(Alignment::Center);
    let content = column![text, detail].spacing(space::S);
    row![Space::new().width(SYMBOL_WIDTH), content].spacing(space::M).into()
}

fn thumbnail<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    let preview = state.preview.as_ref().filter(|(id, _)| *id == job.id).map(|(_, p)| p);
    let picture = state.small_picture(job).or(preview);
    let symbol = super::symbol(job);
    let content: Element<_> = match picture {
        Some(_) => cover(picture, symbol),
        None => icon(symbol, size::ICON).color(color::TEXT_DISABLED).into(),
    };
    let show = match Asset::of(job) {
        Some(_) => Some(Message::OpenIn3d(job.id)),
        None if Item::of(job).is_some() => Some(Message::OpenInMaterials(job.id)),
        None => match job.spec.training {
            Some(training) => Some(Message::Training(Edit::Open(training))),
            None => is_result(job).then_some(Message::ShowResult(job.id)),
        },
    };
    let button = button(container(content).center(Fill))
        .width(THUMBNAIL)
        .height(THUMBNAIL)
        .padding(0)
        .on_press_maybe(show.clone())
        .style(|_, _| button::Style {
            background: Some(color::CONTROL.into()),
            border: border::rounded(radius::S),
            ..Default::default()
        });
    Focus::press(button, show).radius(radius::S).into()
}
