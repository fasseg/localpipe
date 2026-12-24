//! What the pages that work in steps share: the lines on the left, the main button below them, a
//! batch of pictures to choose from, and the latest results along the bottom.
//!
//! Only one step is open. The others are a single line with what was chosen in them, or with what
//! they are waiting for.

use iced::widget::{Space, column, container, responsive, row, scrollable, stack};
use iced::{Alignment, Element, Fill, Theme, border};
use lp_core::api::{Command, EngineState};
use lp_core::{ErrorKind, Job, JobId, JobStatus};
use lucide_icons::Icon;

use super::create::Fit;
use super::create::canvas::{TILE_BORDER, TILE_HEIGHT, bar_below, centred, preview};
use super::{line, working};
use crate::state::studio::STEP_HEIGHT;
use crate::state::{Message, State};
use crate::theme::{self, color, radius, size, space};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Action, Kind, action, bar, body, caption, cover, elide, icon, message, soft, spinner, tile,
    tip_above,
};

/// One line on the left.
pub struct Header {
    pub number: usize,
    pub name: &'static str,
    /// What was chosen in it, or what it needs before it can start.
    pub summary: String,
    pub is_open: bool,
    /// There is something to do in it.
    pub reached: bool,
    pub done: bool,
    pub working: bool,
    pub open: Message,
}

pub fn header<'a>(step: Header) -> Element<'a, Message> {
    let Header { is_open, reached, .. } = step;
    let mark: Element<_> = if step.working {
        spinner(size::ICON, color::ACCENT)
    } else if step.done && !is_open {
        icon(Icon::Check, size::ICON).color(color::ACCENT).into()
    } else {
        let (shade, fill) = match (is_open, reached) {
            (true, _) => (color::ON_ACCENT, color::ACCENT),
            (_, true) => (color::TEXT_SOFT, color::CONTROL),
            _ => (color::TEXT_DISABLED, color::CARD),
        };
        container(caption(step.number.to_string()).color(shade))
            .center(20)
            .style(move |_: &Theme| {
                container::Style::default().background(fill).border(border::rounded(10))
            })
            .into()
    };
    let shade = match (is_open, reached) {
        (true, _) => color::TEXT,
        (_, true) => color::TEXT_SOFT,
        _ => color::TEXT_DISABLED,
    };
    let summary = (!is_open).then(|| {
        let shade = if reached { color::TEXT_MUTED } else { color::TEXT_DISABLED };
        let text = if step.working { "Working".into() } else { step.summary };
        elide(text, size::CAPTION, shade)
    });
    let content = row![container(mark).center_x(20), body(step.name).color(shade)]
        .push(container(summary).width(Fill).align_right(Fill))
        .spacing(space::M)
        .align_y(Alignment::Center);
    let open = (reached && !is_open).then_some(step.open);
    let button = iced::widget::button(container(content).center_y(Fill))
        .width(Fill)
        .height(STEP_HEIGHT - 1.0)
        .padding([0.0, space::L])
        .on_press_maybe(open.clone())
        .style(|_, status| {
            use iced::widget::button::{Status, Style};
            let hovered = matches!(status, Status::Hovered | Status::Pressed);
            Style { background: hovered.then(|| color::CARD.into()), ..Style::default() }
        });
    Focus::press(button, open).radius(0.0).into()
}

/// The line of a step and, if it is open, its settings.
pub fn step<'a>(
    header: Element<'a, Message>,
    content: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let content =
        content.map(|it| container(it).padding(iced::Padding::new(space::L).top(space::XS)));
    column![header, content, line()].into()
}

/// The main button of the open step. `help` stands above it and replaces the hint.
pub fn footer<'a>(
    button: Action<'a, Message>,
    help: Option<Element<'a, Message>>,
    hint: impl iced::advanced::text::IntoFragment<'a>,
    fit: Fit,
) -> Element<'a, Message> {
    let button = button.wide().height(fit.pick(44.0, 40.0));
    if let Some(help) = help {
        let content = column![help, button].spacing(space::M);
        return container(content).padding([space::M, space::L]).into();
    }
    let hint = caption(hint).align_x(Alignment::Center);
    let content =
        column![button, container(hint).center_x(Fill)].spacing(fit.pick(space::S, space::XS));
    container(content).padding([0.0, space::L]).center_y(fit.bottom()).into()
}

/// Exclusive choices as tiles, with `columns` of them in a line.
pub fn choices<'a>(
    choices: impl IntoIterator<Item = (&'a str, bool, Message)>,
    columns: usize,
    height: f32,
) -> Element<'a, Message> {
    let mut tiles = choices
        .into_iter()
        .map(|(name, selected, message)| {
            let shade = if selected { color::TEXT } else { color::TEXT_SOFT };
            let content = container(body(name).color(shade)).center(Fill);
            let tile = tile(content, selected, message.clone()).width(Fill).height(height);
            Element::from(Focus::press(tile, Some(message)))
        })
        .peekable();
    let mut rows = column![].spacing(space::S);
    while tiles.peek().is_some() {
        rows = rows.push(row(tiles.by_ref().take(columns)).spacing(space::S));
    }
    rows.into()
}

pub fn waiting(state: &State) -> &'static str {
    match state.engine {
        EngineState::Starting | EngineState::Restarting { .. } => {
            "The engine is starting. This can take a minute"
        }
        EngineState::Stopped | EngineState::Failed { .. } | EngineState::NotInstalled => {
            "It waits until the engine is started"
        }
        _ if state.running_training().is_some() => {
            "It waits for a training. Pause that one in the queue to make this first"
        }
        _ => "It waits for other jobs in the queue",
    }
}

// --- The stage ---

/// Pictures of one description, of which one is taken.
pub struct Batch<'a> {
    pub jobs: Vec<&'a Job>,
    /// Width by height.
    pub ratio: f32,
    pub taken: Option<JobId>,
    pub heading: &'static str,
    pub help: &'static str,
    pub pick: fn(JobId) -> Message,
}

/// All of them, as large as possible.
pub fn batch<'a>(state: &'a State, batch: Batch<'a>) -> Element<'a, Message> {
    let Batch { jobs, ratio, taken, heading, help, pick } = batch;
    let count = jobs.len();
    let grid = responsive(move |area| {
        let gap = space::M;
        // The number of columns that leaves the most room for each picture.
        let height_with = |columns: usize| {
            let rows = count.div_ceil(columns) as f32;
            let width = (area.width - gap * (columns as f32 - 1.0)) / columns as f32;
            ((area.height - gap * (rows - 1.0)) / rows).min(width / ratio).max(1.0)
        };
        let columns =
            (1..=count).max_by(|a, b| height_with(*a).total_cmp(&height_with(*b))).unwrap_or(1);
        let height = height_with(columns).floor();
        let rows = jobs.chunks(columns).map(|jobs| {
            let tiles = jobs.iter().map(|job| {
                let choice = choice(state, job, taken == Some(job.id), help, pick(job.id));
                container(choice).width((height * ratio).floor()).height(height).into()
            });
            row(tiles).spacing(gap).into()
        });
        container(column(rows).spacing(gap)).center(Fill).into()
    });
    column![
        container(soft(heading)).center_y(52).padding([0.0, space::L]),
        container(grid).padding(iced::Padding::new(space::L).top(0)).width(Fill).height(Fill)
    ]
    .into()
}

fn choice<'a>(
    state: &'a State,
    job: &'a Job,
    taken: bool,
    help: &'a str,
    pick: Message,
) -> Element<'a, Message> {
    let frame = |content: Element<'a, Message>| {
        container(content).center(Fill).padding(space::S).style(|_: &Theme| {
            container::Style::default().background(color::PANEL).border(border::rounded(radius::M))
        })
    };
    match job.status {
        JobStatus::Queued => {
            let content =
                column![icon(Icon::Clock, 20.0).color(color::TEXT_MUTED), soft("Waiting")]
                    .spacing(space::S)
                    .align_x(Alignment::Center);
            frame(content.into()).into()
        }
        JobStatus::Running => match preview(state, job) {
            Some(picture) => stack![
                cover(Some(picture), Icon::Image),
                container(spinner(20.0, color::TEXT)).align_right(Fill).padding(space::M)
            ]
            .into(),
            None => frame(spinner(24.0, color::TEXT_SOFT)).into(),
        },
        JobStatus::Succeeded => {
            let path = state.output(job);
            let picture = path.as_deref().and_then(|path| state.images.best(path));
            let failed = path.as_deref().is_none_or(|path| state.images.failed(path));
            if failed {
                return frame(caption("The file is missing").into()).into();
            }
            let content = container(cover(picture.or_else(|| preview(state, job)), Icon::Image));
            let tile = tile(content.padding(3), taken, pick.clone()).width(Fill).height(Fill);
            tip_above(Focus::press(tile, Some(pick)), help)
        }
        JobStatus::Failed | JobStatus::Cancelled | JobStatus::Interrupted => {
            let text = job.error.as_ref().map_or("This picture was not finished.", |e| &e.message);
            let (label, retry) = working::needs_less_memory(job).unwrap_or_else(|| {
                let retry = Command::Retry { job: job.id, low_memory: false };
                ("Try again", Message::Send(retry))
            });
            let content = column![
                icon(Icon::CircleAlert, 20.0).color(color::DANGER),
                soft(text).align_x(Alignment::Center),
                action(Kind::Secondary, label, Some(retry)).height(32.0),
            ];
            frame(content.spacing(space::S).align_x(Alignment::Center).into()).into()
        }
    }
}

/// A job went wrong. `what` says in a few words what could not be made.
pub fn problem<'a>(job: &'a Job, what: &'static str, back: Message) -> Element<'a, Message> {
    let retry = Message::Send(Command::Retry { job: job.id, low_memory: false });
    let again = |kind| action(kind, "Try again", Some(retry.clone())).icon(Icon::RotateCcw);
    let heading = match job.error.as_ref().map(|error| error.kind) {
        Some(ErrorKind::OutOfMemory) => "Not enough graphics memory",
        Some(ErrorKind::EngineCrashed) => "The engine stopped working",
        _ => what,
    };
    let text = match &job.error {
        Some(error) => error.message.as_str(),
        None => "localpipe was closed before it was finished.",
    };
    let actions = match working::needs_less_memory(job) {
        Some((label, message)) => {
            row![action(Kind::Primary, label, Some(message)), again(Kind::Secondary)]
        }
        None => row![again(Kind::Primary)],
    };
    let symbol = icon(Icon::CircleAlert, 32.0).color(color::DANGER);
    let back = action(Kind::Ghost, "Back", Some(back));
    centred(
        message(symbol.into(), heading, text)
            .push(Space::new().height(space::S))
            .push(actions.push(back).spacing(space::S)),
    )
}

/// Says above the stage that something is not there yet.
pub fn busy<'a>(what: &'static str) -> Element<'a, Message> {
    let content = row![spinner(14.0, color::TEXT_SOFT), soft(what)];
    let content = content.spacing(space::S).align_y(Alignment::Center);
    let bubble = container(content).padding([space::S, space::M]);
    container(bubble.style(theme::floating)).padding(space::M).into()
}

/// The line below the stage while something is being made.
pub fn progress<'a>(state: &'a State, job: &'a Job, cancel: Message) -> Element<'a, Message> {
    if job.status == JobStatus::Running {
        return bar_below(working::view(state, job, cancel));
    }
    let stopped = matches!(
        state.engine,
        EngineState::Stopped | EngineState::Failed { .. } | EngineState::NotInstalled
    );
    let start = Some(Message::Send(Command::StartEngine));
    let start = stopped.then(|| action(Kind::Secondary, "Start engine", start));
    let content = row![
        spinner(size::ICON, color::TEXT_SOFT),
        body(waiting(state)).width(Fill),
        start,
        action(Kind::Secondary, "Cancel", Some(cancel)).icon(Icon::X)
    ];
    bar_below(content.spacing(space::M).align_y(Alignment::Center).into())
}

// --- The latest results ---

pub fn strip<'a>(tiles: Vec<Element<'a, Message>>, height: f32) -> Option<Element<'a, Message>> {
    if tiles.is_empty() {
        return None;
    }
    let tiles = row(tiles).spacing(space::S).align_y(Alignment::Center);
    let tiles = container(tiles).padding([0.0, space::L]).center_y(height);
    let tiles = scrollable(tiles)
        .direction(scrollable::Direction::Horizontal(bar()))
        .style(theme::scrollbar)
        .width(Fill);
    Some(column![line(), tiles].into())
}

/// One job in the strip.
pub fn result<'a>(
    state: &'a State,
    job: &'a Job,
    tag: Option<&'static str>,
    selected: bool,
    message: Message,
) -> Element<'a, Message> {
    let shade = |alpha| {
        move |_: &Theme| {
            container::Style::default()
                .background(color::CANVAS.scale_alpha(alpha))
                .border(border::rounded(radius::S))
        }
    };
    let busy = match job.status {
        JobStatus::Running => {
            Some(container(spinner(20.0, color::TEXT)).center(Fill).style(shade(0.5)))
        }
        JobStatus::Queued => Some(container(caption("Waiting")).center(Fill).style(shade(0.7))),
        _ => None,
    };
    let tag = tag.filter(|_| busy.is_none()).map(|tag| {
        let text = caption(tag).size(11).color(color::TEXT);
        container(container(text).padding([1.0, 5.0]).style(shade(0.8)))
            .align_bottom(Fill)
            .padding(2)
    });
    // The words would lie on top of the symbol.
    let picture = (job.status != JobStatus::Queued)
        .then(|| cover(state.small_picture(job), super::symbol(job)));
    let content =
        container(stack![picture, busy, tag]).padding(TILE_BORDER).width(Fill).height(Fill);
    let tile = tile(content, selected, message.clone()).width(TILE_HEIGHT).height(TILE_HEIGHT);
    tip_above(Focus::press(tile, Some(message)), &job.spec.title)
}
