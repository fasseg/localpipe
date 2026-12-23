//! Which model makes the image. Also used for the first step to a 3D model.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::AddonKind;
use lp_core::api::ModelState;
use lucide_icons::Icon;

use crate::format;
use crate::state::create::{Create, Message as Edit};
use crate::state::workflow::{Base, Use};
use crate::state::{Menu, Message, State};
use crate::theme::{color, size, space};
use crate::view::{MENU_START, button_id, choose, line, menu};
use crate::widgets::{body, caption, elide, entry, icon, note, select, soft};

/// `which` is the menu of this form and `edit` turns its changes into messages.
pub fn view<'a>(
    state: &'a State,
    form: &'a Create,
    which: Menu,
    edit: fn(Edit) -> Message,
    compact: bool,
) -> Element<'a, Message> {
    let base = form.base();
    let name = state.base_name(&base).to_owned();
    let name = elide(name, size::BODY, color::TEXT);
    let about = (!compact).then(|| elide(about(state, &base), size::CAPTION, color::TEXT_MUTED));
    let symbol = icon(Icon::Box, 18.0).color(color::TEXT_SOFT);
    let content = row![symbol, column![name, about].spacing(2).width(Fill)]
        .spacing(space::M)
        .align_y(Alignment::Center);
    let (open, toggle) = (state.is_open(which), Message::OpenMenu(which));
    let button = select(button_id(which), content, if compact { 38.0 } else { 50.0 }, open, toggle);
    let picker = menu(state, which, button, 400.0, move || list(state, &form.base(), edit));

    let info = |text: String| note(Icon::Info, color::TEXT_SOFT, text);
    let hint = if base != form.chosen {
        let task = match form.purpose {
            Use::Edit => "edit with words",
            Use::Repaint => "repaint an area",
            _ => "follow a pose, depth or outline",
        };
        let name = state.base_name(&form.chosen);
        Some(info(format!("Used because {name} cannot {task}.")))
    } else if form.purpose_changed {
        let now =
            if form.purpose == Use::Edit { "edited with words" } else { "changed as a whole" };
        Some(info(format!("With this model, the picture is {now}.")))
    } else {
        None
    };
    column![picker, hint].spacing(space::XS + 2.0).into()
}

fn about(state: &State, base: &Base) -> String {
    let model = state.base_model(base);
    match base {
        Base::ZImage => "Realistic people and scenes, fast".into(),
        Base::Qwen => "Edits with words, text in images".into(),
        Base::Flux => "Edits with words, fine detail".into(),
        Base::Checkpoint(_) if model.is_some() => "SDXL, for SDXL LoRAs".into(),
        Base::Checkpoint(_) => format!("Your checkpoint, {}", state.known().family(base).name()),
    }
}

fn list<'a>(state: &'a State, current: &Base, edit: fn(Edit) -> Message) -> Element<'a, Message> {
    let bases = state.bases();
    let start = bases.iter().position(|base| base == current).unwrap_or(0);
    let lines = bases.into_iter().enumerate().map(|(index, base)| {
        let model = state.base_model(&base);
        let ready = state.is_ready(&base);
        let mark: Option<Element<_>> = if base == *current {
            Some(icon(Icon::Check, size::ICON).color(color::ACCENT).into())
        } else {
            let state = model.map(|model| state.model_state(&model.id)).filter(|_| !ready);
            let text = match (state, model) {
                (Some(ModelState::Downloading { .. }), _) => Some("Downloading".into()),
                (Some(_), Some(model)) => Some(format::bytes(model.total_size())),
                _ => None,
            };
            text.map(|text| {
                let symbol = icon(Icon::Download, 14.0).color(color::TEXT_MUTED);
                let content = row![symbol, caption(text)].spacing(space::XS);
                content.align_y(Alignment::Center).into()
            })
        };
        let licence = match model.map(|model| model.commercial.as_str()) {
            Some("no") => " · no commercial use",
            Some("limited") => " · commercial use limited",
            _ => "",
        };
        let text = column![
            elide(state.base_name(&base).to_owned(), size::BODY, color::TEXT),
            caption(format!("{}{licence}", about(state, &base))),
        ];
        let content =
            row![text.spacing(2).width(Fill), mark].spacing(space::M).align_y(Alignment::Center);
        let id = (index == start).then_some(MENU_START);
        entry(content, id, Some(choose(edit(Edit::Model(base)))))
    });
    let more = row![
        icon(Icon::Search, size::ICON).color(color::TEXT_SOFT),
        body("Find more checkpoints online")
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);
    let find = choose(Message::FindOnline(AddonKind::Checkpoint));
    let intro = container(soft("Models for this image")).padding([space::XS, space::M]);
    column![intro]
        .extend(lines)
        .push(container(line()).padding([space::XS, 0.0]))
        .push(entry(more, None, Some(find)))
        .into()
}
