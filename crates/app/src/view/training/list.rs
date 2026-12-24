//! All trainings, and the choice of one for pictures from the library.

use iced::widget::{Space, column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::{JobId, Training};
use lucide_icons::Icon;

use super::edit;
use crate::state::images::Quality;
use crate::state::training::{Message as Edit, Standing};
use crate::state::{Message, State};
use crate::theme::{color, size, space};
use crate::view::PAGE_WIDTH;
use crate::widgets::focus::Focus;
use crate::widgets::{
    Action, Kind, action, body, caption, cover, dot, elide, entry, icon, message, scroll, soft,
    spinner, tile,
};

const COVER: f32 = 64.0;

pub fn new_button<'a>() -> Element<'a, Message> {
    let new: Action<'_, _> = action(Kind::Primary, "New LoRA", Some(edit(Edit::New)));
    new.icon(Icon::Plus).height(34.0).into()
}

pub fn list(state: &State) -> Element<'_, Message> {
    let trainings = &state.training.list;
    if trainings.is_empty() {
        let new = action(Kind::Primary, "New LoRA", Some(edit(Edit::New))).icon(Icon::Plus);
        let content = message(
            icon(Icon::GraduationCap, 36.0).color(color::TEXT_MUTED).into(),
            "Teach it something of your own",
            "A LoRA is a small file that shows the image model one character, one object or one \
             style. You make it from 10 to 30 of your own pictures, in about a quarter of an \
             hour. You can also drop pictures here.",
        )
        .push(Space::new().height(space::S))
        .push(new);
        return container(content).center(Fill).into();
    }
    let about = soft("LoRAs that you teach with your own pictures. They work with Z-Image Turbo.");
    let cards = trainings.iter().map(|training| card(state, training));
    let content = column![about, column(cards).spacing(space::S)].spacing(space::L);
    let content = container(content.max_width(PAGE_WIDTH)).padding(space::XL).center_x(Fill);
    scroll(content).height(Fill).into()
}

fn picture<'a>(state: &'a State, training: &Training, side: f32) -> Element<'a, Message> {
    let file = training.pictures.first().map(|picture| state.absolute(&picture.file));
    let picture = file.and_then(|file| state.images.ready(&file, Quality::Thumbnail));
    container(cover(picture, Icon::GraduationCap)).width(side).height(side).into()
}

fn card<'a>(state: &'a State, training: &'a Training) -> Element<'a, Message> {
    let standing = state.standing(training);
    let symbol: Option<Element<_>> = match &standing {
        standing if standing.is_busy() => Some(spinner(14.0, color::ACCENT)),
        Standing::Kept => Some(icon(Icon::Check, 14.0).color(color::ACCENT).into()),
        Standing::Stopped(_) => Some(icon(Icon::CircleAlert, 14.0).color(color::DANGER).into()),
        Standing::Paused(_) => Some(icon(Icon::Pause, 14.0).color(color::TEXT_SOFT).into()),
        _ => None,
    };
    let about = row![symbol, soft(standing.text())].spacing(space::S).align_y(Alignment::Center);
    let text = column![elide(&training.name, size::BODY, color::TEXT), about].spacing(space::XS);
    let is_news = state.training.news.contains(&training.id);
    let content = row![
        picture(state, training, COVER),
        text.width(Fill),
        is_news.then(|| dot(color::ACCENT)),
        icon(Icon::ChevronRight, size::ICON).color(color::TEXT_MUTED),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);
    let open = edit(Edit::Open(training.id));
    let card = tile(container(content).padding([space::M, space::L]), false, open.clone());
    Focus::press(card.width(Fill), Some(open)).into()
}

/// The entries of the question which LoRA some pictures are for.
pub fn choose<'a>(state: &'a State, jobs: &'a [JobId]) -> Element<'a, Message> {
    let line = |symbol: Element<'a, Message>, text: Element<'a, Message>, training| {
        let content = row![symbol, text].spacing(space::M).align_y(Alignment::Center);
        entry(content, None, Some(edit(Edit::Take(training, jobs.to_vec()))))
    };
    let new = container(icon(Icon::Plus, size::ICON)).center(40);
    let new = line(new.into(), body("A new LoRA").into(), None);
    let known = state.training.list.iter().map(|training| {
        let about = caption(state.standing(training).text());
        let text = column![elide(&training.name, size::BODY, color::TEXT), about].spacing(2);
        line(picture(state, training, 40.0), text.width(Fill).into(), Some(training.id))
    });
    let lines = column![new].extend(known);
    container(scroll(lines)).max_height(320).into()
}
