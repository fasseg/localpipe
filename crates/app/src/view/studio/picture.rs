//! Step 1: describe the object or bring a picture of it.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, container, row, text_editor};
use iced::{Alignment, Element, Fill};
use lucide_icons::Icon;

use super::{Edit, edit};
use crate::state::create::Message as Words;
use crate::state::studio::prepare::Kind as Object;
use crate::state::studio::{From, Look, MAX_PICTURES, Unsuitable};
use crate::state::{Menu, Message, OFFERED_RESULTS, State};
use crate::theme::{self, color, size, space};
use crate::view::create::{Fit, full_text, model};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, caption, cover, elide, field, gap, icon, icon_button, label, note,
    segmented, spinner, tile,
};

fn words(message: Words) -> Message {
    edit(Edit::Words(message))
}

pub fn view(state: &State, fit: Fit) -> Element<'_, Message> {
    let from = state.studio.from;
    let choice = [
        (None, "Describe it", from == From::Words, edit(Edit::From(From::Words))),
        (None, "Use a picture", from == From::Picture, edit(Edit::From(From::Picture))),
    ];
    let content = match from {
        From::Words => description(state, fit),
        From::Picture => chosen(state),
    };
    column![segmented(choice, true), content].spacing(fit.pick(space::L, space::M)).into()
}

pub fn placeholder(kind: Object) -> &'static str {
    match kind {
        Object::Prop => "For example: old iron lantern with a wooden handle",
        Object::Character => "For example: knight in worn plate armour with a blue cape",
        Object::Piece => "For example: mossy stone wall with a wooden gate",
    }
}

fn description(state: &State, fit: Fit) -> Element<'_, Message> {
    let studio = &state.studio;
    let form = &studio.words;
    let kinds =
        Object::ALL.map(|kind| (None, kind.name(), studio.kind == kind, edit(Edit::Kind(kind))));
    let about = match studio.kind {
        Object::Prop => "One object, seen from slightly above",
        Object::Character => "Whole body with arms held away, so that it can be animated later",
        Object::Piece => "A wall, door, pillar or other part to build levels from",
    };
    let kinds = column![segmented(kinds, true), caption(about)].spacing(space::XS + 2.0);

    let editor = text_editor(&form.prompt)
        .placeholder(placeholder(studio.kind))
        .on_action(|action| words(Words::Prompt(action)))
        .key_binding(|press| {
            let enter = press.key == Key::Named(Named::Enter);
            if enter && press.modifiers == Modifiers::CTRL {
                Some(text_editor::Binding::Custom(Message::Generate))
            } else {
                text_editor::Binding::from_key_press(press)
            }
        })
        .size(size::BODY)
        .line_height(1.45)
        .padding(fit.pick(space::M, 10.0))
        .height(fit.pick(112.0, 84.0))
        .style(theme::editor);
    let tip = match studio.kind {
        Object::Character => {
            "Only the character. A pose with stretched out arms, a plain background and even light \
             are always added, because a 3D model needs them."
        }
        _ => {
            "Only the object itself. A plain background and even light are always added, because a \
             3D model needs them."
        }
    };
    let full = full_text(state, form, words);
    let prompt = column![label("What should it be?"), editor, caption(tip), full].spacing(space::S);

    let count = form.images;
    let set = |count| words(Words::Images(count));
    let images = row![
        label("Pictures to choose from"),
        gap(),
        icon_button(Kind::Secondary, Icon::Minus, "One less", (count > 1).then(|| set(count - 1))),
        container(body(count.to_string())).center_x(40),
        icon_button(
            Kind::Secondary,
            Icon::Plus,
            "One more",
            (count < MAX_PICTURES).then(|| set(count + 1))
        ),
    ]
    .align_y(Alignment::Center);
    let model = model::view(state, form, Menu::StudioModel, words, fit.compact);
    let model = column![label("Image model"), model].spacing(space::S);
    column![kinds, prompt, images, model].spacing(fit.pick(space::L, space::M)).into()
}

fn chosen(state: &State) -> Element<'_, Message> {
    let studio = &state.studio;
    let current: Option<Element<_>> = if studio.importing {
        let content = row![spinner(size::ICON, color::TEXT_SOFT), label("Opening the picture")];
        Some(content.spacing(space::S).align_y(Alignment::Center).into())
    } else {
        studio.picture.as_ref().map(|picture| {
            let about = match picture.look {
                Look::Pending => "Opening".into(),
                Look::Missing => "The file is missing or damaged".into(),
                Look::Known(seen) => format!("{} × {}", seen.size.0, seen.size.1),
            };
            let name = if studio.title.is_empty() { "Your picture" } else { &studio.title };
            let text = column![elide(name, size::BODY, color::TEXT), caption(about)];
            let problem = picture
                .seen()
                .and_then(|seen| seen.problem())
                .map(|problem| note(Icon::TriangleAlert, color::TEXT, unsuitable(problem)));
            column![text.spacing(2), problem].spacing(space::S).into()
        })
    };
    let current =
        current.map(|current| container(current).padding(space::M).width(Fill).style(theme::hint));

    let file = action(Kind::Secondary, "Choose a file", Some(edit(Edit::PickFile)));
    let file = file.icon(Icon::FolderOpen).wide();
    let ready = !state.picture_path.trim().is_empty();
    let take = edit(Edit::ImportPath);
    let path = field("Or paste the path of a file", &state.picture_path, Message::PicturePath)
        .on_submit(take.clone());
    let use_it =
        icon_button(Kind::Secondary, Icon::ArrowRight, "Use this file", ready.then_some(take));
    let path = row![path, use_it].spacing(space::S).align_y(Alignment::Center);
    let drop = caption("You can also drop a picture on this window.");

    let recent: Vec<Element<_>> = state
        .recent()
        .take(OFFERED_RESULTS)
        .map(|job| {
            let message = edit(Edit::Pick(job.id));
            let content = container(cover(state.small_picture(job), Icon::Image));
            let tile = tile(content.padding(3).center(Fill), false, message.clone());
            Focus::press(tile.width(72).height(72), Some(message)).into()
        })
        .collect();
    let recent = (!recent.is_empty()).then(|| {
        let tiles = row(recent).spacing(space::S).wrap().vertical_spacing(space::S);
        column![label("Or one of your latest images"), tiles].spacing(space::S)
    });
    let advice = note(
        Icon::Lightbulb,
        color::TEXT_SOFT,
        "Best is one object from the front or slightly from the side, completely visible, with \
         even light.",
    );
    let ways = column![file, path, drop].spacing(space::S);
    column![current, ways, recent, advice].spacing(space::L).into()
}

pub fn unsuitable(problem: Unsuitable) -> &'static str {
    match problem {
        Unsuitable::Tiny => "This picture is far too small to see an object in it.",
        Unsuitable::Small => {
            "This picture is small, so the model gets blurred colours. At least 1024 pixels on \
             each side are better."
        }
        Unsuitable::Long => {
            "This picture is very long and narrow. A single object in a nearly square picture \
             works best."
        }
    }
}

/// Icon of the kind of object, for an empty stage.
pub fn symbol(kind: Object) -> Icon {
    match kind {
        Object::Prop => Icon::Box,
        Object::Character => Icon::PersonStanding,
        Object::Piece => Icon::BrickWall,
    }
}

pub fn picture_icon<'a>(symbol: Icon) -> Element<'a, Message> {
    icon(symbol, 36.0).color(color::TEXT_MUTED).into()
}
