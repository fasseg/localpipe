//! The large image, what is known about it, and the strip of results.

use iced::widget::{Space, column, container, responsive, row, scrollable, stack};
use iced::{Alignment, Element, Fill, Size, Theme, border};
use lp_core::api::{Command, EngineState};
use lp_core::{ErrorKind, Job, JobStatus};
use lucide_icons::Icon;

use super::line;
use crate::format;
use crate::state::create::{Message as Edit, Shown};
use crate::state::images::{Key, Picture, Quality, Slot};
use crate::state::made::{Made, is_result};
use crate::state::mask::{self, Mask};
use crate::state::training;
use crate::state::{Message, RECENT_RESULTS, State, summary};
use crate::theme::{self, color, radius, size, space};
use crate::view::{actions, working, zoom_controls};
use crate::widgets::focus::Focus;
use crate::widgets::stage::{Content, Stage};
use crate::widgets::{
    Kind, action, bar, cover, elide, icon, icon_button, message, segmented, slide, soft, spinner,
    tile, tip_above,
};

pub const TILE_HEIGHT: f32 = 72.0;
pub const TILE_BORDER: f32 = 4.0;
const EXAMPLES: [(&str, &str); 3] = [
    (
        "A person",
        "Close-up portrait of an old fisherman in a yellow raincoat, soft morning light, shallow \
         depth of field, 85mm photograph",
    ),
    (
        "A scene",
        "Misty mountain valley at sunrise, pine forest, a small wooden cabin with a lit window, \
         photorealistic, wide angle",
    ),
    (
        "A game prop",
        "Weathered wooden treasure chest with iron fittings, three-quarter view, centred on a \
         plain light grey background, studio lighting",
    ),
];

pub fn view(state: &State) -> Element<'_, Message> {
    if state.create.shown == Shown::Mask {
        let content = mask_editor(state);
        return container(content)
            .width(Fill)
            .height(Fill)
            .style(theme::fill(color::CANVAS))
            .into();
    }
    let content = match state.shown_job() {
        None => empty(),
        Some(job) => match job.status {
            JobStatus::Queued => waiting(state),
            JobStatus::Running | JobStatus::Succeeded => {
                column![picture(state, job), line(), details(state, job)].into()
            }
            JobStatus::Failed | JobStatus::Cancelled | JobStatus::Interrupted => problem(job),
        },
    };
    container(content).width(Fill).height(Fill).style(theme::fill(color::CANVAS)).into()
}

pub fn centred<'a>(content: iced::widget::Column<'a, Message>) -> Element<'a, Message> {
    container(content).center(Fill).padding(space::XL).into()
}

fn empty<'a>() -> Element<'a, Message> {
    let examples = EXAMPLES.map(|(name, prompt)| {
        action(Kind::Secondary, name, Some(Message::Create(Edit::Example(prompt)))).into()
    });
    let content = message(
        icon(Icon::Image, 36.0).color(color::TEXT_MUTED).into(),
        "Your image appears here",
        "Write a prompt and press Generate, or start from an example.",
    )
    .push(Space::new().height(space::S))
    .push(row(examples).spacing(space::S));
    centred(content)
}

fn waiting(state: &State) -> Element<'_, Message> {
    let busy = || spinner(28.0, color::TEXT_SOFT);
    centred(match &state.engine {
        EngineState::Stopped | EngineState::Failed { .. } | EngineState::NotInstalled => {
            let start = Some(Message::Send(Command::StartEngine));
            message(
                icon(Icon::Power, 32.0).color(color::TEXT_MUTED).into(),
                "The engine is not running",
                "Your images are in the queue and start as soon as the engine does.",
            )
            .push(Space::new().height(space::S))
            .push(action(Kind::Secondary, "Start engine", start).icon(Icon::Play))
        }
        EngineState::Ready if state.running_training().is_some() => {
            let pause = state.running_training().map(|run| training::Message::Pause(run.id));
            let pause = action(Kind::Secondary, "Pause the training", pause.map(Message::Training));
            message(
                busy(),
                "A training is running",
                "Your image waits until it is finished. If you pause the training, the image is \
                 made first. Nothing is lost, and \"Go on\" continues it later.",
            )
            .push(Space::new().height(space::S))
            .push(pause.icon(Icon::Pause))
        }
        EngineState::Ready => message(busy(), "Next in line", "This image starts in a moment."),
        EngineState::Stopping => message(
            busy(),
            "The engine is stopping",
            "Your images stay in the queue until you start it again.",
        ),
        EngineState::Starting | EngineState::Restarting { .. } => {
            message(busy(), "The engine is starting", "This can take up to a minute.")
        }
    })
}

fn problem(job: &Job) -> Element<'_, Message> {
    let retry = |low_memory| Some(Message::Send(Command::Retry { job: job.id, low_memory }));
    let again = |kind| action(kind, "Try again", retry(false)).icon(Icon::RotateCcw);
    let Some(error) = &job.error else {
        let cancelled = job.status == JobStatus::Cancelled;
        let content = message(
            icon(Icon::Ban, 32.0).color(color::TEXT_MUTED).into(),
            if cancelled { "Cancelled" } else { "Interrupted" },
            "This image was not finished.",
        )
        .push(Space::new().height(space::S))
        .push(again(Kind::Secondary));
        return centred(content);
    };
    let heading = match error.kind {
        ErrorKind::OutOfMemory => "Not enough graphics memory",
        ErrorKind::EngineCrashed => "The engine stopped working",
        _ => "This image could not be made",
    };
    let actions = if error.kind == ErrorKind::OutOfMemory {
        let less = action(Kind::Primary, "Retry with less memory", retry(true));
        row![less.icon(Icon::MemoryStick), again(Kind::Secondary)]
    } else {
        row![again(Kind::Primary)]
    };
    let symbol = icon(Icon::CircleAlert, 32.0).color(color::DANGER);
    centred(
        message(symbol.into(), heading, &error.message)
            .push(Space::new().height(space::S))
            .push(actions.spacing(space::S)),
    )
}

pub fn preview<'a>(state: &'a State, job: &Job) -> Option<&'a Picture> {
    state.preview.as_ref().filter(|(id, _)| *id == job.id).map(|(_, picture)| picture)
}

fn picture<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    let size = Made::of(job).map_or((1024, 1024), |made| made.size());
    let output = state.output(job);
    let best = output.as_deref().and_then(|path| state.images.best(path));
    let full = output.as_deref().and_then(|path| state.images.ready(path, Quality::Full));
    // The last preview is larger than a thumbnail.
    let picture = full.or_else(|| preview(state, job)).or(best);
    let content: Element<_> = if output.as_deref().is_some_and(|path| state.images.failed(path)) {
        container(message(
            icon(Icon::ImageOff, 32.0).color(color::TEXT_MUTED).into(),
            "The image cannot be opened",
            "The file was moved, deleted or damaged outside localpipe.",
        ))
        .center(Fill)
        .into()
    } else if let Some(picture) = picture {
        Stage::new(Content::One(picture), size, state.zoom, Message::Zoom).into()
    } else {
        placeholder(size)
    };
    let shown = picture.is_some() && is_result(job);
    let zoom = shown.then(|| {
        let controls = zoom_controls(state.zoom, Message::ZoomStep, Message::ZoomFit);
        container(controls).style(theme::floating)
    });
    let zoom = container(zoom).align_right(Fill).padding(space::M);
    let content = container(content).padding(space::L).width(Fill).height(Fill);
    stack![content, zoom].into()
}

/// An empty frame in the shape of the picture that is about to appear.
pub fn placeholder<'a>((width, height): (u32, u32)) -> Element<'a, Message> {
    let natural = Size::new(width as f32, height as f32);
    let frame = responsive(move |area| {
        let size = natural * crate::state::zoom::fit(natural, area);
        let frame = container(spinner(28.0, color::TEXT_SOFT))
            .center_x(size.width)
            .center_y(size.height)
            .style(|_| {
                let frame = container::Style::default().background(color::PANEL);
                frame.border(border::rounded(radius::S))
            });
        container(frame).center(Fill).into()
    });
    frame.into()
}

/// The starting picture with the brush.
fn mask_editor(state: &State) -> Element<'_, Message> {
    let source = state.create.sources.first();
    let path = source.map(|source| state.absolute(&source.path));
    let picture = path.as_deref().and_then(|path| state.images.best(path));
    let (Some(mask), Some(picture)) = (&state.create.mask, picture) else {
        let failed = path.is_some_and(|path| {
            matches!(state.images.get(&Key::File(path, Quality::Full)), Some(Slot::Failed))
        });
        return if failed {
            centred(message(
                icon(Icon::ImageOff, 32.0).color(color::TEXT_MUTED).into(),
                "The picture cannot be opened",
                "Remove it and choose another one.",
            ))
        } else {
            container(spinner(28.0, color::TEXT_SOFT)).center(Fill).into()
        };
    };
    let size = match source.map(|source| source.size) {
        Some(crate::state::create::Measured::Known(width, height)) => (width, height),
        _ => (1024, 1024),
    };
    let stage = Stage::new(Content::One(picture), size, state.zoom, Message::Zoom)
        .brush(mask, Message::Mask);
    let hint = mask.is_empty().then(|| {
        let text = soft("Paint over what should change. The right button erases.");
        let bubble = container(text).padding([space::S, space::M]).style(theme::floating);
        container(bubble).align_bottom(Fill).center_x(Fill).padding(space::XL)
    });
    let stage = container(stage).padding(space::L).width(Fill).height(Fill);
    column![mask_tools(state, mask), line(), stack![stage, hint]].into()
}

fn mask_tools<'a>(state: &'a State, mask: &'a Mask) -> Element<'a, Message> {
    let tools = responsive(move |area| {
        container(mask_buttons(state, mask, area.width < 560.0)).center_y(Fill).into()
    });
    container(tools).height(52).padding([0.0, space::L]).style(theme::fill(color::WINDOW)).into()
}

fn mask_buttons<'a>(state: &State, mask: &Mask, narrow: bool) -> Element<'a, Message> {
    let can = |possible: bool, message| possible.then_some(Message::Mask(message));
    let kind = |eraser| Message::Mask(mask::Message::Eraser(eraser));
    let kinds = segmented(
        [
            (Some(Icon::Brush), if narrow { "" } else { "Paint" }, !mask.eraser, kind(false)),
            (Some(Icon::Eraser), if narrow { "" } else { "Erase" }, mask.eraser, kind(true)),
        ],
        false,
    );
    let kinds = tip_above(kinds, "Paint or erase. The right mouse button always erases.");
    let range = *mask::BRUSH.start() as i32..=*mask::BRUSH.end() as i32;
    let slider = slide(range, mask.brush as i32, 1, |size| {
        Message::Mask(mask::Message::Brush(size.unsigned_abs()))
    });
    let slider = tip_above(
        container(slider).width(Fill).max_width(140),
        "Brush size. Also with the mouse wheel or the [ and ] keys.",
    );
    let button = |symbol, help, message| icon_button(Kind::Ghost, symbol, help, message);
    let undo = can(mask.can_undo(), mask::Message::Undo);
    let redo = can(mask.can_redo(), mask::Message::Redo);
    let clear = can(!mask.is_empty(), mask::Message::Clear);
    let invert = can(true, mask::Message::Invert);
    row![
        kinds,
        container(slider).width(Fill),
        button(Icon::Undo2, "Undo (Ctrl + Z)", undo),
        button(Icon::Redo2, "Redo (Ctrl + Shift + Z)", redo),
        button(Icon::Contrast, "Invert: swap painted and unpainted", invert),
        button(Icon::Trash2, "Clear everything", clear),
        zoom_controls(state.zoom, Message::ZoomStep, Message::ZoomFit),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center)
    .into()
}

/// Progress while the image is being made, otherwise how it was made.
fn details<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    let elapsed = state.elapsed(job).map(format::duration);
    if job.status == JobStatus::Running {
        let cancel = Message::Send(Command::Cancel(job.id));
        return bar_below(working::view(state, job, cancel));
    }
    made(state, job, elapsed)
}

fn made<'a>(state: &'a State, job: &'a Job, elapsed: Option<String>) -> Element<'a, Message> {
    let time = elapsed.map_or(String::new(), |time| format!(" · {time}"));
    let facts = format!("{}{time}", summary(job));
    let prompt = Made::of(job).map_or(job.spec.title.as_str(), |made| made.prompt());
    let content = responsive(move |area| {
        let text = column![
            elide(prompt, size::BODY, color::TEXT),
            elide(facts.clone(), size::CAPTION, color::TEXT_MUTED),
        ];
        let text = text.spacing(space::XS).width(Fill);
        let content = row![text, actions::bar(state, job, area.width < 820.0)];
        container(content.spacing(space::M).align_y(Alignment::Center)).center_y(Fill).into()
    });
    bar_below(content.into())
}

pub fn bar_below(content: Element<'_, Message>) -> Element<'_, Message> {
    container(content)
        .center_y(68)
        .padding([0.0, space::L])
        .style(theme::fill(color::WINDOW))
        .into()
}

/// The running job and the latest results.
pub fn strip(state: &State, height: f32) -> Option<Element<'_, Message>> {
    let shown = state.shown_job().map(|job| job.id);
    let running = state.jobs.running().find(|job| Made::of(job).is_some());
    let live = running.map(|job| {
        let content = tile_content(preview(state, job), true);
        let show = Message::Create(Edit::Show(Shown::Latest));
        result_tile(job, content, shown == Some(job.id), show)
    });
    let results = state.recent().take(RECENT_RESULTS).map(|job| {
        let content = tile_content(state.small_picture(job).or_else(|| preview(state, job)), false);
        result_tile(job, content, shown == Some(job.id), Message::ShowResult(job.id))
    });
    let tiles: Vec<_> = live.into_iter().chain(results).collect();
    if tiles.is_empty() {
        return None;
    }
    let tiles = container(row(tiles).spacing(space::S)).padding([0.0, space::L]).center_y(height);
    let tiles = scrollable(tiles)
        .direction(scrollable::Direction::Horizontal(bar()))
        .style(theme::scrollbar)
        .width(Fill);
    Some(column![line(), tiles].into())
}

pub fn tile_content<'a>(picture: Option<&Picture>, busy: bool) -> Element<'a, Message> {
    let content: Element<_> = match picture {
        Some(_) => cover(picture, Icon::Image),
        None => Space::new().into(),
    };
    if !busy {
        return content;
    }
    let shade = container(spinner(20.0, color::TEXT)).center(Fill).style(|_: &Theme| {
        container::Style::default()
            .background(color::CANVAS.scale_alpha(0.5))
            .border(border::rounded(radius::S))
    });
    stack![content, shade].into()
}

fn result_tile<'a>(
    job: &'a Job,
    content: Element<'a, Message>,
    selected: bool,
    message: Message,
) -> Element<'a, Message> {
    let (width, height) = Made::of(job).map_or((1, 1), |made| made.size());
    let ratio = (width as f32 / height as f32).clamp(0.5, 2.0);
    let content = container(content).padding(TILE_BORDER).width(Fill).height(Fill);
    let tile = tile(content, selected, message.clone())
        .width(((TILE_HEIGHT - 2.0 * TILE_BORDER) * ratio + 2.0 * TILE_BORDER).round())
        .height(TILE_HEIGHT);
    tip_above(Focus::press(tile, Some(message)), &job.spec.title)
}
