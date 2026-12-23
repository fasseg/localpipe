//! The first run: installs the engine, then offers the models that Create needs.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::api::{Command, ModelState, SetupState};
use lucide_icons::Icon;

use super::{line, models};
use crate::state::{Message, State};
use crate::theme::{self, color, size, space};
use crate::widgets::{
    Kind, action, body, caption, disclosure, gap, icon, log, scroll, soft, spinner, subtitle,
};

const WIDTH: f32 = 620.0;
const LOG_HEIGHT: f32 = 180.0;

fn screen<'a>(
    heading: &'a str,
    introduction: &'a str,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let brand = row![icon(Icon::Aperture, 22.0).color(color::ACCENT), subtitle("localpipe")]
        .spacing(space::M)
        .align_y(Alignment::Center);
    let header = column![
        iced::widget::text(heading).size(size::HERO),
        body(introduction).color(color::TEXT_SOFT).line_height(1.5)
    ]
    .spacing(space::M);
    let content = column![brand, header, content.into()].spacing(space::XL).max_width(WIDTH);
    let content = container(content).padding(space::XL).center_x(Fill);
    container(scroll(content)).center_y(Fill).into()
}

pub fn engine(state: &State) -> Element<'_, Message> {
    match &state.setup {
        SetupState::Idle => welcome(state),
        SetupState::Running { .. } => running(state),
        SetupState::Failed { message } => failed(state, message),
    }
}

fn welcome(state: &State) -> Element<'_, Message> {
    let item = |symbol, name, text: String| {
        row![
            container(icon(symbol, 20.0).color(color::TEXT_SOFT)).padding([2.0, 0.0]),
            column![body(name), soft(text)].spacing(space::XS).width(Fill)
        ]
        .spacing(space::L)
    };
    let folder = state.paths.data().display();
    let facts = column![
        item(
            Icon::Cpu,
            "The engine, about 16 GB",
            "Runs the image models on your AMD graphics card. This is installed now.".into(),
        ),
        line(),
        item(
            Icon::Image,
            "The image model, about 12 GB",
            "Makes realistic images of people and scenes. You can download it in the next step."
                .into(),
        ),
        line(),
        item(
            Icon::FolderLock,
            "Everything stays in one folder",
            format!("Nothing is installed on your system. All files go to {folder}"),
        ),
    ]
    .spacing(space::L);
    let start = action(Kind::Primary, "Install the engine", Some(Message::Send(Command::RunSetup)))
        .icon(Icon::Download)
        .height(44.0);
    let start = row![start, caption("Takes a while. You can cancel and start again later.")]
        .spacing(space::L)
        .align_y(Alignment::Center);
    screen(
        "Welcome",
        "Make images on your own graphics card. Your prompts and images stay on this computer. \
         The engine has to be downloaded once before you can start.",
        column![container(facts).padding(space::L).style(theme::card), start].spacing(space::XL),
    )
}

fn running(state: &State) -> Element<'_, Message> {
    let cancel = Some(Message::Send(Command::CancelSetup));
    let content = column![
        container(steps(state, spinner(size::ICON, color::ACCENT)))
            .padding(space::L)
            .width(Fill)
            .style(theme::card),
        setup_log(state, action(Kind::Secondary, "Cancel", cancel).into()),
    ];
    screen(
        "Installing the engine",
        "This can take 10 minutes or more, depending on your connection. Keep localpipe open.",
        content.spacing(space::L),
    )
}

fn failed<'a>(state: &'a State, reason: &'a str) -> Element<'a, Message> {
    let mark = icon(Icon::CircleX, size::ICON).color(color::DANGER);
    let steps = (!state.setup_steps.is_empty()).then(|| {
        container(steps(state, mark.into())).padding(space::L).width(Fill).style(theme::card)
    });
    let problem = row![
        container(icon(Icon::CircleAlert, 18.0).color(color::DANGER)).padding([1.0, 0.0]),
        body(reason).width(Fill)
    ]
    .spacing(space::M);
    let again = action(Kind::Primary, "Try again", Some(Message::Send(Command::RunSetup)))
        .icon(Icon::RotateCcw);
    let content = column![
        container(problem).padding(space::L).width(Fill).style(theme::alert),
        steps,
        setup_log(state, again.into()),
    ];
    screen(
        "The installation stopped",
        "Finished steps are kept. Trying again continues with the one that failed.",
        content.spacing(space::L),
    )
}

/// `current` marks the last step, all earlier ones are done.
fn steps<'a>(state: &'a State, current: Element<'a, Message>) -> Element<'a, Message> {
    let mut current = Some(current);
    let last = state.setup_steps.len().saturating_sub(1);
    let rows = state.setup_steps.iter().enumerate().map(|(index, step)| {
        let mark = if index == last { current.take() } else { None };
        let done = mark.is_none();
        let mark =
            mark.unwrap_or_else(|| icon(Icon::Check, size::ICON).color(color::TEXT_MUTED).into());
        let text = body(step).color(if done { color::TEXT_MUTED } else { color::TEXT });
        row![container(mark).center_x(20), text].spacing(space::M).align_y(Alignment::Center).into()
    });
    column(rows).spacing(space::M).into()
}

/// The log toggle with the main action on the right, and the log below.
fn setup_log<'a>(state: &'a State, main: Element<'a, Message>) -> Element<'a, Message> {
    let open = state.setup_log_open;
    let label = if open { "Hide log" } else { "Show log" };
    let toggle = disclosure(label, open, Message::ToggleSetupLog);
    let text = open.then(|| {
        let lines: Vec<&str> = state.setup_log.iter().map(String::as_str).collect();
        let text = lines.join("\n");
        log(text.clone(), LOG_HEIGHT, Message::Copy(text))
    });
    column![row![toggle, gap(), main].align_y(Alignment::Center), text].spacing(space::M).into()
}

pub fn first_models(state: &State) -> Element<'_, Message> {
    let needed: Vec<_> = state.first_models().iter().filter_map(|id| state.model(id)).collect();
    let started = needed.iter().any(|m| *state.model_state(&m.id) != ModelState::Missing);
    let cards = needed.into_iter().map(|model| models::card(state, model, Kind::Primary));
    let (label, kind, note) = if started {
        ("Continue", Kind::Primary, "The download goes on in the background.")
    } else {
        ("Skip for now", Kind::Secondary, "You can download it later on the Models page.")
    };
    let next = row![action(kind, label, Some(Message::FinishFirstRun)), caption(note)]
        .spacing(space::L)
        .align_y(Alignment::Center);
    screen(
        "The engine is installed",
        "One thing is left: the model that makes the images.",
        column![column(cards).spacing(space::M), next].spacing(space::XL),
    )
}
