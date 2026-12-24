//! What can be done with a finished picture, as buttons.

use iced::widget::{column, container, row};
use iced::{Alignment, Element};
use lp_core::Job;
use lucide_icons::Icon;

use super::{MENU_START, button_id, choose, line, menu};
use crate::state::actions::{Action, On, upscale};
use crate::state::made::is_model;
use crate::state::materials::item::Item;
use crate::state::workflow::Use;
use crate::state::{Menu, Message, State};
use crate::theme::{color, size, space};
use crate::widgets::{Kind, action, body, entry, icon, icon_button};

struct Offer {
    action: Action,
    symbol: Icon,
    name: &'static str,
    help: &'static str,
}

const fn offer(action: Action, symbol: Icon, name: &'static str, help: &'static str) -> Offer {
    Offer { action, symbol, name, help }
}

const VARIATIONS: Offer = offer(
    Action::Variations,
    Icon::Images,
    "Variations",
    "Makes 4 images that are similar to this one",
);
const UPSCALE: Offer =
    offer(Action::Upscale, Icon::Expand, "Upscale 2×", "Makes it twice as large with more detail");
const START: Offer = offer(
    Action::Start(Use::Change),
    Icon::ImagePlus,
    "Start from this",
    "Uses it as the starting picture",
);
const REPAINT: Offer =
    offer(Action::Start(Use::Repaint), Icon::Brush, "Repaint an area", "Changes only a part of it");
const EDIT: Offer = offer(
    Action::Start(Use::Edit),
    Icon::MessageSquareText,
    "Edit with words",
    "Says what to change",
);
const CUT_OUT: Offer = offer(
    Action::RemoveBackground,
    Icon::Scissors,
    "Remove background",
    "Makes a copy with a transparent background",
);
const MAKE_3D: Offer =
    offer(Action::Make3d, Icon::Box, "Make 3D model", "Leads to the 3D page with this picture");
const OPEN_3D: Offer = offer(
    Action::OpenIn3d,
    Icon::Box,
    "Open in 3D",
    "Continues with it on the 3D page, with all its settings",
);
const MAKE_TEXTURE: Offer = offer(
    Action::MakeTexture,
    Icon::Grid3x3,
    "Make a texture",
    "Leads to the Materials page with this picture",
);
const OPEN_MATERIALS: Offer = offer(
    Action::OpenInMaterials,
    Icon::SwatchBook,
    "Open in Materials",
    "Continues with it on the Materials page, with all its settings",
);
const FOR_LORA: Offer = offer(
    Action::UseForTraining,
    Icon::GraduationCap,
    "Use for a LoRA",
    "Teaches a LoRA with this picture",
);
const COMPARE: Offer =
    offer(Action::Compare, Icon::Columns2, "Compare", "Shows it next to another picture");
const REUSE: Offer =
    offer(Action::Reuse, Icon::Undo2, "Reuse settings", "Fills the form to make it again");
const FOLDER: Offer =
    offer(Action::OpenFolder, Icon::FolderOpen, "Open folder", "Opens your file manager");
const DELETE: Offer = offer(Action::Delete, Icon::Trash2, "Delete", "Deletes the file for good");

fn message(state: &State, job: &Job, offer: &Offer) -> Option<Message> {
    let possible = match offer.action {
        Action::Upscale => upscale(job).is_some(),
        Action::Compare => state.can_compare(job),
        _ => true,
    };
    possible.then_some(Message::Act(On { action: offer.action, job: job.id }))
}

/// The most useful actions in one line, the others in a menu.
pub fn bar<'a>(state: &'a State, job: &'a Job, narrow: bool) -> Element<'a, Message> {
    let direct = [&VARIATIONS, &UPSCALE, &START].map(|offer| {
        let message = message(state, job, offer);
        if narrow {
            return icon_button(Kind::Secondary, offer.symbol, tooltip(state, job, offer), message);
        }
        action(Kind::Secondary, offer.name, message).icon(offer.symbol).height(32.0).into()
    });
    let rest = &[
        &MAKE_3D,
        &MAKE_TEXTURE,
        &FOR_LORA,
        &CUT_OUT,
        &REPAINT,
        &EDIT,
        &COMPARE,
        &REUSE,
        &FOLDER,
        &DELETE,
    ];
    row![favourite(job)]
        .extend(direct)
        .push(more(state, job, rest))
        .spacing(space::S)
        .align_y(Alignment::Center)
        .into()
}

/// All actions for the narrow panel in the library.
pub fn panel<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    let button = |offer: &Offer| {
        let message = message(state, job, offer);
        action(Kind::Secondary, offer.name, message).icon(offer.symbol).height(32.0).wide()
    };
    let show = Message::Act(On { action: Action::Show, job: job.id });
    let show = action(Kind::Secondary, "Open", Some(show)).icon(Icon::Maximize2).height(32.0);
    let rest =
        &[&MAKE_3D, &MAKE_TEXTURE, &FOR_LORA, &CUT_OUT, &REPAINT, &EDIT, &REUSE, &FOLDER, &DELETE];
    column![
        row![show.wide(), favourite(job), more(state, job, rest)].spacing(space::S),
        row![button(&START), button(&VARIATIONS)].spacing(space::S),
        row![button(&UPSCALE), button(&COMPARE)].spacing(space::S),
    ]
    .spacing(space::S)
    .into()
}

/// For everything that is no plain picture, which only one page works with.
pub fn asset_panel<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    let offer = match () {
        () if Item::of(job).is_some() => &OPEN_MATERIALS,
        () if is_model(job) => &OPEN_3D,
        () => &MAKE_3D,
    };
    let open = action(Kind::Secondary, offer.name, message(state, job, offer));
    let open = open.icon(offer.symbol).height(32.0).wide();
    row![open, favourite(job), more(state, job, &[&FOLDER, &DELETE])].spacing(space::S).into()
}

/// The same below the stage, where it is open already.
pub fn asset_bar<'a>(state: &'a State, job: &'a Job) -> Element<'a, Message> {
    row![favourite(job), more(state, job, &[&FOLDER, &DELETE])].spacing(space::S).into()
}

fn tooltip(state: &State, job: &Job, offer: &Offer) -> &'static str {
    match offer.action {
        Action::Upscale if message(state, job, offer).is_none() => "It is already large enough",
        Action::Upscale => "Upscale 2×: twice as large with more detail",
        Action::Variations => "Variations: 4 images that are similar to this one",
        Action::Start(_) => "Start from this: use it as the starting picture",
        _ => offer.help,
    }
}

fn favourite<'a>(job: &Job) -> Element<'a, Message> {
    let message = Message::Act(On { action: Action::Favourite, job: job.id });
    let (kind, help) = if job.favourite {
        (Kind::On, "Remove from favourites")
    } else {
        (Kind::Secondary, "Add to favourites")
    };
    icon_button(kind, Icon::Heart, help, Some(message))
}

fn more<'a>(state: &'a State, job: &'a Job, offers: &'a [&'a Offer]) -> Element<'a, Message> {
    let open = Some(Message::OpenMenu(Menu::More));
    let button = action(Kind::Secondary, "More", open).height(32.0).id(button_id(Menu::More));
    menu(state, Menu::More, button, 230.0, || {
        let lines = offers.iter().enumerate().map(|(index, offer)| {
            let danger = offer.action == Action::Delete;
            let shade = if danger { color::DANGER } else { color::TEXT_SOFT };
            let name = body(offer.name).color_maybe(danger.then_some(color::DANGER));
            let content = row![icon(offer.symbol, size::ICON).color(shade), name]
                .spacing(space::M)
                .align_y(Alignment::Center);
            let id = (index == 0).then_some(MENU_START);
            let line_above = danger.then(|| container(line()).padding([space::XS, 0.0]));
            let message = message(state, job, offer).map(choose);
            column![line_above, entry(content, id, message)].into()
        });
        column(lines).into()
    })
}
