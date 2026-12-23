//! Cards for everything in the catalogue.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::Model;
use lp_core::api::{Command, ModelState};
use lucide_icons::Icon;

use super::{download, page};
use crate::format;
use crate::state::{Dialog, Message, State};
use crate::theme::{self, color, size, space};
use crate::widgets::{Kind, action, badge, body, caption, icon, icon_button, soft, subtitle};

pub fn view(state: &State) -> Element<'_, Message> {
    let models = &state.catalog.models;
    let installed = models.iter().filter(|m| *state.model_state(&m.id) == ModelState::Installed);
    let (count, bytes) =
        installed.fold((0, 0), |(count, bytes), model| (count + 1, bytes + model.total_size()));
    let introduction = if count == 0 {
        "Models do the actual work. They are downloaded once and then run on this computer.".into()
    } else {
        format!("{count} of {} installed, {} on disk", models.len(), format::bytes(bytes))
    };
    let cards = models.iter().map(|model| card(state, model, Kind::Secondary));
    page("Models", introduction, column(cards).spacing(space::M))
}

/// `download` is the look of the button that fetches a missing model.
pub fn card<'a>(state: &'a State, model: &'a Model, download: Kind) -> Element<'a, Message> {
    let current = state.model_state(&model.id);
    let commercial = match model.commercial.as_str() {
        "yes" => "Commercial use allowed",
        "limited" => "Commercial use limited",
        _ => "No commercial use",
    };
    let needed = state.first_models().contains(&model.id).then(|| badge("Needed for Create"));
    let gated = model.gated.then(|| badge("Needs a login"));
    let text = column![
        row![subtitle(&model.name), needed, gated].spacing(space::M).align_y(Alignment::Center),
        body(&model.purpose).color(color::TEXT_SOFT),
        caption(format!(
            "{} · {} · {commercial}",
            format::bytes(model.total_size()),
            model.licence
        )),
    ]
    .spacing(space::S)
    .width(Fill);
    let main = row![text, controls(state, model, current, download)]
        .spacing(space::L)
        .align_y(Alignment::Center);
    container(
        column![main, download::status(current), download::login(state, model)].spacing(space::L),
    )
    .padding(space::L)
    .width(Fill)
    .style(theme::card)
    .into()
}

fn controls<'a>(
    state: &State,
    model: &'a Model,
    current: &ModelState,
    kind: Kind,
) -> Element<'a, Message> {
    let id = || model.id.clone();
    let download = |label, symbol| {
        action(kind, label, Some(Message::Send(Command::DownloadModel(id())))).icon(symbol)
    };
    let delete = |help| {
        let ask = Message::Open(Dialog::DeleteModel(id()));
        icon_button(Kind::Ghost, Icon::Trash2, help, Some(ask))
    };
    let buttons = match current {
        // The note below tells what to do first.
        ModelState::Missing | ModelState::Failed { .. } if state.lacks_key(model) => row![],
        ModelState::Missing => row![download("Download", Icon::Download)],
        ModelState::Paused { .. } => {
            row![download("Resume", Icon::Play), delete("Delete the partial download")]
        }
        ModelState::Failed { .. } => row![download("Try again", Icon::RotateCcw)],
        ModelState::Waiting | ModelState::Downloading { .. } => {
            let pause = Some(Message::Send(Command::PauseDownload(id())));
            row![action(Kind::Secondary, "Pause", pause).icon(Icon::Pause)]
        }
        ModelState::Verifying => row![],
        ModelState::Installed => {
            let installed = row![
                icon(Icon::Check, size::ICON).color(color::ACCENT),
                soft("Installed").color(color::TEXT)
            ];
            row![
                installed.spacing(space::S).align_y(Alignment::Center),
                delete("Delete this model")
            ]
        }
    };
    buttons.spacing(space::S).align_y(Alignment::Center).into()
}
