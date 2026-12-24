//! LoRAs and checkpoints: what is installed, and finding more.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::AddonKind;
use lucide_icons::Icon;

use super::{line, menu, training};
use crate::state::addons::{Message as Change, Tab};
use crate::state::{Menu, Message, State};
use crate::theme::{color, size, space};
use crate::view::{MENU_START, button_id, choose};
use crate::widgets::{Kind, action, body, caption, entry, gap, icon, segmented, soft, spinner};

mod installed;
mod online;

/// Width of the detail panel on the right.
const PANEL_WIDTH: f32 = 332.0;

pub fn view(state: &State) -> Element<'_, Message> {
    if let Some(open) = state.visible_training() {
        return training::view(state, open);
    }
    let tab = |symbol, name, tab| {
        let message = Message::Addons(Change::Tab(tab));
        (Some(symbol), name, state.addons.tab == tab, message)
    };
    let tabs = segmented(
        [
            tab(Icon::HardDrive, "Installed", Tab::Installed),
            tab(Icon::Globe, "Find online", Tab::Online),
            tab(Icon::GraduationCap, "Make your own", Tab::Own),
        ],
        false,
    );
    let import = action(Kind::Secondary, "Add a file", Some(Message::OpenMenu(Menu::ImportAddon)))
        .icon(Icon::FilePlus)
        .height(34.0)
        .id(button_id(Menu::ImportAddon));
    let import = menu(state, Menu::ImportAddon, import, 320.0, || {
        let kind = |kind, name, about, id| {
            let text = column![body(name), caption(about)].spacing(2);
            let symbol = icon(kind_symbol(kind), size::ICON).color(color::TEXT_SOFT);
            let content = row![symbol, text].spacing(space::M).align_y(Alignment::Center);
            entry(content, id, Some(choose(Message::PickAddon(kind))))
        };
        let lora = "A small file that adds a style or a character";
        let checkpoint = "A complete image model of the SDXL family";
        column![
            kind(AddonKind::Lora, "LoRA", lora, Some(MENU_START)),
            kind(AddonKind::Checkpoint, "Checkpoint", checkpoint, None),
        ]
        .into()
    });
    let copying = state.addons.importing.first().map(|name| {
        let text = match state.addons.importing.len() {
            1 => format!("Adding {name}"),
            count => format!("Adding {count} files"),
        };
        row![spinner(size::ICON, color::TEXT_SOFT), soft(text)]
            .spacing(space::S)
            .align_y(Alignment::Center)
    });
    let button = if state.addons.tab == Tab::Own { training::new_button() } else { import };
    let header = row![tabs, gap(), copying, button].spacing(space::M).align_y(Alignment::Center);
    let content = match state.addons.tab {
        Tab::Installed => installed::view(state),
        Tab::Online => online::view(state),
        Tab::Own => training::list(state),
    };
    column![container(header).center_y(60).padding([0.0, space::L]), line(), content]
        .width(Fill)
        .into()
}

fn kind_symbol(kind: AddonKind) -> Icon {
    match kind {
        AddonKind::Lora => Icon::Puzzle,
        AddonKind::Checkpoint => Icon::Box,
    }
}

fn kind_name(kind: AddonKind) -> &'static str {
    match kind {
        AddonKind::Lora => "LoRA",
        AddonKind::Checkpoint => "Checkpoint",
    }
}

/// Whether images made with an add-on may be sold.
fn sell(allowed: Option<bool>) -> &'static str {
    match allowed {
        Some(true) => "Images may be sold",
        Some(false) => "Images may not be sold",
        None => "Not known whether images may be sold",
    }
}
