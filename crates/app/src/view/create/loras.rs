//! LoRAs for the next image.

use iced::widget::{column, container, row, toggler};
use iced::{Alignment, Element, Fill};
use lp_core::{Addon, AddonKind, Fit};
use lucide_icons::Icon;

use crate::state::create::{LORA_STRENGTH, LoraRow, LoraState, Message as Edit};
use crate::state::images::Quality;
use crate::state::{Menu, Message, State};
use crate::theme::{self, color, size, space};
use crate::view::{MENU_START, button_id, choose, line, menu};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, caption, chip, cover, elide, entry, gap, icon, icon_button, label, message,
    note, slide,
};

/// More would push everything else out of view.
const SHOWN_WORDS: usize = 8;

pub fn view(state: &State) -> Element<'_, Message> {
    let form = &state.create;
    let add = action(Kind::Secondary, "Add", Some(Message::OpenMenu(Menu::Lora)))
        .icon(Icon::Plus)
        .height(28.0)
        .id(button_id(Menu::Lora));
    let add = menu(state, Menu::Lora, add, 340.0, || picker(state));
    let used = form.loras.len();
    let count = (used > 0).then(|| caption(used.to_string()));
    let header = row![label("LoRAs"), count, gap(), add].spacing(space::S);
    let rows = form.loras.iter().enumerate().map(|(index, row)| entry_of(state, index, row));
    column![header.align_y(Alignment::Center)].extend(rows).spacing(space::S).into()
}

fn entry_of<'a>(state: &'a State, index: usize, lora: &'a LoraRow) -> Element<'a, Message> {
    let known = state.known();
    let addon = known.addon(AddonKind::Lora, &lora.file);
    let base = state.create.base();
    let fit = known.lora_state(&lora.file, &base);
    let usable = fit.is_usable();
    let active = usable && lora.on;

    let toggled = Message::Create(Edit::ToggleLora(index));
    let press = toggled.clone();
    let switch = toggler(active)
        .on_toggle_maybe(usable.then_some(move |_| press.clone()))
        .size(18)
        .style(theme::toggler_style);
    let switch = Focus::press(switch, usable.then_some(toggled)).radius(9.0);
    let name = addon.map_or(lora.file.as_str(), |addon| &addon.name);
    let shade = if active { color::TEXT } else { color::TEXT_MUTED };
    let remove = Some(Message::Create(Edit::RemoveLora(index)));
    let header = row![
        switch,
        container(elide(name, size::BODY, shade)).width(Fill),
        active.then(|| caption(strength(lora.strength)).color(color::TEXT)),
        icon_button(Kind::Ghost, Icon::X, "Take this LoRA out", remove),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);

    let model = state.base_name(&base).to_owned();
    let warn = |text: String| Some(note(Icon::TriangleAlert, color::TEXT_SOFT, text));
    let hint = match fit {
        LoraState::Fits => None,
        LoraState::Partly(family) => {
            warn(format!("Made for {}. It works, but may look different.", family.name()))
        }
        LoraState::WrongModel(family) => {
            let family = crate::format::plain(family.name(), 40);
            warn(format!("Not used: made for {family}, not for {model}."))
        }
        LoraState::UnknownFamily => {
            warn("Not used: choose its model family on the LoRAs page first.".into())
        }
        LoraState::NotInstalled => warn("Not used: it is not installed any more.".into()),
    };
    let slider = active.then(|| {
        slide(LORA_STRENGTH, lora.strength, 5, move |value| {
            Message::Create(Edit::LoraStrength(index, value))
        })
    });
    let words = addon.filter(|addon| active && !addon.trigger_words.is_empty()).map(|addon| {
        let words = addon.trigger_words.iter().take(SHOWN_WORDS).map(|word| {
            let shown = crate::format::plain(word, 32);
            chip(shown, Some(Message::Create(Edit::Insert(word.clone()))))
        });
        let words = row(words).spacing(space::XS).wrap().vertical_spacing(space::XS);
        column![caption("Click a word to add it to the prompt"), words].spacing(space::XS)
    });
    let content = column![header, hint, slider, words].spacing(space::S);
    container(content).padding([space::S, space::M]).width(Fill).style(theme::card).into()
}

/// "0.80"
pub fn strength(hundredths: i32) -> String {
    format!("{:.2}", f64::from(hundredths) / 100.0)
}

fn picker(state: &State) -> Element<'_, Message> {
    let family = state.current_family();
    let fit = |addon: &Addon| addon.family.as_ref().map_or(Fit::No, |f| f.fits(&family));
    let mut loras: Vec<&Addon> = state
        .addons
        .list
        .iter()
        .filter(|addon| addon.kind == AddonKind::Lora && fit(addon) != Fit::No)
        .filter(|addon| !state.create.loras.iter().any(|row| row.file == addon.file))
        .collect();
    loras.sort_by_cached_key(|addon| {
        (fit(addon) != Fit::Yes, !addon.favourite, addon.name.to_lowercase())
    });
    let find = Message::FindOnline(AddonKind::Lora);
    if loras.is_empty() {
        let find = action(Kind::Secondary, "Find LoRAs online", Some(choose(find)))
            .icon(Icon::Search)
            .id(MENU_START);
        let content = message(
            icon(Icon::Puzzle, 24.0).color(color::TEXT_MUTED).into(),
            "Nothing to add",
            format!("There is no other LoRA for {} on this computer.", family.name()),
        );
        let content = content.push(container(find).padding([space::S, 0.0]));
        return container(content).center_x(Fill).padding(space::M).into();
    }
    let lines = loras.into_iter().enumerate().map(|(index, addon)| {
        let preview = addon.preview.as_deref();
        let picture = preview.and_then(|path| state.images.ready(path, Quality::Thumbnail));
        let about = match fit(addon) {
            Fit::Partly => format!(
                "Made for {}, may look different",
                addon.family.as_ref().map_or("another model", |family| family.name())
            ),
            _ => addon.trigger_words.join(", "),
        };
        let about = (!about.is_empty()).then(|| elide(about, size::CAPTION, color::TEXT_MUTED));
        let content = row![
            container(cover(picture, Icon::Puzzle)).width(40).height(40),
            column![elide(&addon.name, size::BODY, color::TEXT), about].spacing(2).width(Fill),
        ]
        .spacing(space::M)
        .align_y(Alignment::Center);
        let add = Message::Create(Edit::AddLora(addon.file.clone()));
        entry(content, (index == 0).then_some(MENU_START), Some(choose(add)))
    });
    let more = row![
        icon(Icon::Search, size::ICON).color(color::TEXT_SOFT),
        body("Find more LoRAs online")
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);
    column(lines)
        .push(container(line()).padding([space::XS, 0.0]))
        .push(entry(more, None, Some(choose(find))))
        .into()
}
