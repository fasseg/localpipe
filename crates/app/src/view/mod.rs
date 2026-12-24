//! Views only read the state. Every page is a function from [`State`] to an element.

mod actions;
mod addons;
mod compare;
mod create;
pub mod dialog;
mod download;
mod export;
mod library;
mod materials;
mod models;
mod queue;
mod settings;
mod setup;
mod sidebar;
mod steps;
mod studio;
mod tools;
mod training;
mod working;

use iced::advanced::text::IntoFragment;
use iced::advanced::widget::Id;
use iced::widget::{Space, column, container, row, stack};
use iced::{Alignment, Element, Fill};
use lp_core::Job;
use lp_core::api::NoticeLevel;
use lp_core::training::{DESCRIBE, TRAIN};
use lucide_icons::Icon;

use crate::state::made::is_model;
use crate::state::materials::item::{Item, Kind as Made};
use crate::state::zoom::Zoom;
use crate::state::{List, Menu, Message, Page, Screen, State, Toast};
use crate::theme::{self, color, size, space};
use crate::widgets::focus::inert;
use crate::widgets::{
    Kind, action, body, elide, entry, gap, icon, icon_button, message, popover, scroll, select,
    soft, spinner, tip_above, title,
};

/// Text lines get hard to read beyond this.
const PAGE_WIDTH: f32 = 860.0;
const MENU_HEIGHT: f32 = 420.0;

/// Where the keyboard starts in an open menu.
pub const MENU_START: Id = Id::new("menu start");
pub const KEY_FIELD: Id = Id::new("key field");

pub fn button_id(menu: Menu) -> Id {
    Id::from(format!("{menu:?} menu"))
}

pub fn list_id(list: List) -> Id {
    match list {
        List::Library => Id::new("library list"),
        List::Addons => Id::new("addons list"),
        List::Online => Id::new("online list"),
        List::Steps => Id::new("steps"),
        List::MaterialSteps => Id::new("material steps"),
        List::TrainingSteps => Id::new("training steps"),
        List::TrainingPictures => Id::new("training pictures"),
    }
}

pub fn root(state: &State) -> Element<'_, Message> {
    let content = match &state.screen {
        Screen::Connecting => {
            let symbol = spinner(28.0, color::TEXT_MUTED);
            container(message(symbol, "Starting localpipe", "Reading your queue and settings."))
                .center(Fill)
                .into()
        }
        Screen::Setup => setup::engine(state),
        Screen::FirstModels => setup::first_models(state),
        Screen::Main => shell(state),
        Screen::Fatal(reason) => fatal(reason),
    };
    let page = container(content).width(Fill).height(Fill).style(theme::fill(color::WINDOW));
    let overlay = if state.closing {
        dialog::closing()
    } else if let Some(open) = &state.dialog {
        dialog::view(state, open)
    } else {
        Space::new().into()
    };
    let covered = state.closing || state.dialog.is_some();
    stack![inert(page, covered), toasts(&state.toasts), overlay].into()
}

fn shell(state: &State) -> Element<'_, Message> {
    let page = match state.page {
        _ if state.compare.is_some() => compare::view(state),
        Page::Create => create::view(state),
        Page::Studio => studio::view(state),
        Page::Materials => materials::view(state),
        Page::Library => library::view(state),
        Page::Addons => addons::view(state),
        Page::Models => models::view(state),
        Page::Settings => settings::view(state),
    };
    row![sidebar::view(state), column![container(page).height(Fill), queue::view(state)]].into()
}

fn toasts(toasts: &[Toast]) -> Element<'_, Message> {
    let cards = toasts.iter().map(|toast| {
        let (symbol, color) = match toast.level {
            NoticeLevel::Info => (Icon::Info, color::TEXT_SOFT),
            NoticeLevel::Warning => (Icon::TriangleAlert, color::TEXT),
            NoticeLevel::Error => (Icon::CircleAlert, color::DANGER),
        };
        let close = icon_button(Kind::Ghost, Icon::X, "Close", Some(Message::CloseToast(toast.id)));
        let content = row![
            container(icon(symbol, size::ICON).color(color)).padding([space::S, 0.0]),
            container(body(&toast.text)).padding([6.0, 0.0]).width(Fill),
            close,
        ]
        .spacing(space::M);
        container(content).width(380).padding([space::S, space::M]).style(theme::floating).into()
    });
    container(column(cards).spacing(space::S)).align_right(Fill).padding(space::L).into()
}

fn fatal(reason: &str) -> Element<'_, Message> {
    let symbol = icon(Icon::CircleAlert, 32.0).color(color::DANGER);
    let content = message(symbol.into(), "Something went wrong", reason)
        .push(Space::new().height(space::S))
        .push(action(Kind::Secondary, "Close localpipe", Some(Message::CloseRequested)));
    container(content).center(Fill).into()
}

/// Title, introduction and content of a page that is mostly text.
fn page<'a>(
    heading: &'a str,
    introduction: impl IntoFragment<'a>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let header = column![title(heading), soft(introduction)].spacing(space::S);
    let content = column![header, content.into()].spacing(space::XL).max_width(PAGE_WIDTH);
    scroll(container(content).padding(space::XL).center_x(Fill)).height(Fill).into()
}

fn line<'a>() -> Element<'a, Message> {
    container(Space::new()).width(Fill).height(1).style(theme::fill(color::LINE)).into()
}

fn upright_line<'a>() -> Element<'a, Message> {
    container(Space::new()).width(1).height(Fill).style(theme::fill(color::LINE)).into()
}

/// Attaches a panel to the button that opens it. `panel` is only built while it is open.
fn menu<'a>(
    state: &State,
    menu: Menu,
    button: impl Into<Element<'a, Message>>,
    width: f32,
    panel: impl FnOnce() -> Element<'a, Message>,
) -> Element<'a, Message> {
    let panel = state.is_open(menu).then(|| {
        let panel = scroll(container(panel()).padding(space::S));
        container(panel).width(width).max_height(MENU_HEIGHT).style(theme::floating).into()
    });
    popover(button, panel, Message::CloseMenu).into()
}

/// A button with the current value that opens a list of all values.
fn dropdown<'a>(
    state: &State,
    which: Menu,
    value: impl IntoFragment<'a>,
    width: f32,
    choices: impl FnOnce() -> Vec<(String, bool, Message)>,
) -> Element<'a, Message> {
    let value = elide(value, size::BODY, color::TEXT);
    let open = state.is_open(which);
    let button = select(button_id(which), value, 34.0, open, Message::OpenMenu(which));
    menu(state, which, button, width, || {
        let choices = choices();
        let start = choices.iter().position(|(_, selected, _)| *selected).unwrap_or(0);
        let lines = choices.into_iter().enumerate().map(|(index, (name, selected, message))| {
            let mark = selected.then(|| icon(Icon::Check, size::ICON).color(color::ACCENT));
            let line = row![body(name), gap(), mark].align_y(Alignment::Center);
            entry(line, (index == start).then_some(MENU_START), Some(choose(message)))
        });
        column(lines).into()
    })
}

/// Stands for the result of a job as long as there is no picture of it.
fn symbol(job: &Job) -> Icon {
    match job.spec.workflow.as_str() {
        TRAIN => Icon::GraduationCap,
        DESCRIBE => Icon::ScanText,
        _ => special_symbol(job).unwrap_or(Icon::Image),
    }
}

/// `None` for plain pictures.
fn special_symbol(job: &Job) -> Option<Icon> {
    Some(match Item::of(job).map(|item| item.kind) {
        Some(Made::Texture) => Icon::Grid3x3,
        Some(Made::Maps) => Icon::Layers,
        Some(Made::Material) => Icon::SwatchBook,
        Some(Made::Pieces) => Icon::BrickWall,
        None if is_model(job) => Icon::Box,
        None => return None,
    })
}

/// Closes the menu before `message` is handled.
fn choose(message: Message) -> Message {
    Message::Choose(Box::new(message))
}

/// Buttons to zoom, with the size in percent of the picture's real size.
fn zoom_controls<'a>(
    zoom: Zoom,
    fit: impl Fn(bool) -> Message,
    whole: Message,
) -> Element<'a, Message> {
    let inwards = Some(fit(true));
    let outwards = (!zoom.is_fit()).then(|| fit(false));
    let label = if zoom.is_fit() { "Fit".into() } else { format!("{:.1}×", zoom.factor) };
    let label = action(Kind::Ghost, label, (!zoom.is_fit()).then_some(whole)).height(32.0);
    row![
        icon_button(Kind::Ghost, Icon::ZoomOut, "Zoom out (-)", outwards),
        tip_above(label, "Show the whole picture (0)"),
        icon_button(Kind::Ghost, Icon::ZoomIn, "Zoom in (+). Also with the mouse wheel.", inwards),
    ]
    .align_y(Alignment::Center)
    .into()
}
