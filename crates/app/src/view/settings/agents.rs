//! Agents on this computer, and on others.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::Settings;
use lucide_icons::Icon;

use super::{card, row_of, switch};
use crate::mcp::remote::Status;
use crate::state::remote_agents::Message as Change;
use crate::state::{Message, State};
use crate::theme::{self, color, size, space};
use crate::widgets::{Kind, action, body, caption, field, icon, icon_button, label, soft, spinner};

/// Connects Claude Code in every project. Agents may then use the files of the project they are in.
const CONNECT: &str = "claude mcp add --scope user localpipe -- localpipe mcp";

fn change(message: Change) -> Message {
    Message::RemoteAgents(message)
}

pub fn view(state: &State) -> Element<'_, Message> {
    let settings = &state.settings;
    let mut rows = vec![
        row_of(
            "Let agents use localpipe",
            "They cannot delete results, change settings or see your keys.",
            false,
            switch(settings.agents, |on| Settings { agents: on, ..settings.clone() }),
        ),
        column![
            body("Connect Claude Code"),
            soft("Run this once in a terminal, then start Claude Code in your project."),
            command(CONNECT.into(), Message::Copy(CONNECT.into())),
        ]
        .spacing(space::S)
        .into(),
    ];
    if settings.agents {
        rows.push(others(state));
    }
    card(
        "Agents",
        Some(
            "Coding agents such as Claude Code can make pictures, 3D models and materials for \
             your project. Their jobs appear in the queue and in the library.",
        ),
        rows,
    )
}

fn command<'a>(text: String, copy: Message) -> Element<'a, Message> {
    let copy = icon_button(Kind::Secondary, Icon::Copy, "Copy the command", Some(copy));
    let text = container(body(text).size(size::LABEL))
        .padding([space::S, space::M])
        .width(Fill)
        .style(theme::fill(color::CONTROL));
    row![text, copy].spacing(space::S).align_y(Alignment::Center).into()
}

/// Agents on other computers.
fn others(state: &State) -> Element<'_, Message> {
    let chosen = &state.settings.remote_agents;
    let toggle = super::toggle(chosen.enabled, change(Change::Enable(!chosen.enabled)));
    let heading = row_of(
        "Let agents on other computers connect",
        "Over your network, while localpipe is open. They need a key, but the connection is not \
         encrypted, so use this only in a network that you trust.",
        false,
        toggle,
    );
    let details = chosen.enabled.then(|| {
        column![address(state), folder(state), status(state)].spacing(space::L).width(Fill)
    });
    column![heading, details].spacing(space::L).into()
}

fn address(state: &State) -> Element<'_, Message> {
    let form = &state.remote_agents;
    let saved = state.settings.remote_agents.address.to_string();
    let save = form.typed().map(|_| change(Change::SaveAddress));
    let text = form.address.as_ref().unwrap_or(&saved);
    let input = field("0.0.0.0:7420", text, |text| change(Change::Address(text)))
        .on_submit(change(Change::SaveAddress));
    let button = form.address.is_some().then(|| action(Kind::Primary, "Save", save).height(34.0));
    let help = if form.address.is_some() && form.typed().is_none() {
        "Enter an address and a port, for example 0.0.0.0:7420"
    } else {
        "0.0.0.0 stands for all networks of this computer. After the colon comes the port."
    };
    let fields = row![input, button].spacing(space::S).align_y(Alignment::Center);
    column![label("Address"), fields, caption(help)].spacing(space::S).into()
}

fn folder(state: &State) -> Element<'_, Message> {
    let chosen = state.settings.remote_agents.folder.as_ref();
    let name = chosen.map_or("None".into(), |folder| folder.display().to_string());
    let shade = if chosen.is_some() { color::TEXT } else { color::TEXT_SOFT };
    let name = container(body(name).color(shade))
        .padding([space::S, space::M])
        .width(Fill)
        .style(theme::fill(color::CONTROL));
    let pick = icon_button(
        Kind::Secondary,
        Icon::FolderOpen,
        "Choose a folder",
        Some(change(Change::PickFolder)),
    );
    let forget = chosen.map(|_| {
        icon_button(Kind::Ghost, Icon::X, "Use no folder", Some(change(Change::Folder(None))))
    });
    let help = if chosen.is_some() {
        "The only folder on this computer that they can read from and export into. Share it with \
         the other computer, so that the files arrive there."
    } else {
        "Without a folder they can make things and look at them, but not export them."
    };
    let fields = row![name, pick, forget].spacing(space::S).align_y(Alignment::Center);
    column![label("Folder of the project"), fields, caption(help)].spacing(space::S).into()
}

fn status(state: &State) -> Element<'_, Message> {
    match &state.remote_agents.status {
        None | Some(Status::Starting) => {
            row![spinner(14.0, color::TEXT_SOFT), soft("Getting ready")]
                .spacing(space::S)
                .align_y(Alignment::Center)
                .into()
        }
        Some(Status::Open(door)) => column![
            body("Connect Claude Code on the other computer"),
            soft("Run this there once. The copied command contains the key."),
            command(door.command_without_key(), change(Change::CopyCommand)),
        ]
        .spacing(space::S)
        .into(),
        Some(Status::Failed(problem)) => {
            let symbol = icon(Icon::CircleAlert, size::ICON).color(color::DANGER);
            row![symbol, soft(problem).width(Fill)].spacing(space::S).into()
        }
    }
}
