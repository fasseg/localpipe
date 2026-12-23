//! Add-ons on this computer, and a form to change what is known about them.

use iced::widget::{Space, column, container, row, stack};
use iced::{Alignment, Element, Fill};
use lp_core::api::Command;
use lp_core::{Addon, AddonKind, Family};
use lucide_icons::Icon;

use super::{PANEL_WIDTH, kind_name, kind_symbol, sell};
use crate::format::{self, plain};
use crate::state::addons::{CELLS, Id, Message as Change, Tab};
use crate::state::create::LORA_STRENGTH;
use crate::state::images::Quality;
use crate::state::{Dialog, List, Menu, Message, State};
use crate::theme::{self, color, size, space};
use crate::view::{dropdown, line, list_id, upright_line};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Gallery, Kind, action, badge, body, caption, cover, elide, field, gallery, gap, icon,
    icon_button, label, message, note, scroll, segmented, slide, soft, subtitle, tile,
};

pub fn view(state: &State) -> Element<'_, Message> {
    let addons = &state.addons;
    if addons.list.is_empty() {
        let find = Some(Message::Addons(Change::Tab(Tab::Online)));
        let content = message(
            icon(Icon::Puzzle, 36.0).color(color::TEXT_MUTED).into(),
            "Nothing installed yet",
            "LoRAs teach a model a style, a character or an object. Checkpoints are complete \
             models. Find some online, or add files that you already have.",
        )
        .push(Space::new().height(space::S))
        .push(action(Kind::Primary, "Find online", find).icon(Icon::Search));
        return container(content).center(Fill).into();
    }
    let kind = |name, kind| (None, name, addons.kind == kind, Message::Addons(Change::Kind(kind)));
    let kinds = segmented(
        [
            kind("All", None),
            kind("LoRAs", Some(AddonKind::Lora)),
            kind("Checkpoints", Some(AddonKind::Checkpoint)),
        ],
        false,
    );
    let search = field("Search", &addons.search, |text| Message::Addons(Change::Search(text)));
    let rescan = Some(Message::Send(Command::RescanAddons));
    let rescan =
        icon_button(Kind::Ghost, Icon::RefreshCw, "Look for files you added by hand", rescan);
    let filters = row![container(search).width(Fill).max_width(300), kinds, gap(), rescan]
        .spacing(space::M)
        .align_y(Alignment::Center);

    let shown = addons.shown();
    let grid: Element<_> = if shown.is_empty() {
        let content = message(
            icon(Icon::SearchX, 32.0).color(color::TEXT_MUTED).into(),
            "Nothing found",
            "Try another word or another kind.",
        );
        container(content).center(Fill).into()
    } else {
        let settings = Gallery {
            id: list_id(List::Addons),
            grid: addons.grid,
            cells: CELLS,
            count: shown.len(),
            on_scroll: |offset| Message::Addons(Change::Scrolled(offset)),
            on_resize: |area| Message::Addons(Change::Resized(area)),
            end: None,
        };
        gallery(settings, |index| card(state, shown[index]))
    };
    let filters = container(filters).padding([space::M, space::L]);
    let main = column![filters, grid].width(Fill);
    let panel = addons.open().map(|addon| {
        let panel = container(details(state, addon)).width(PANEL_WIDTH).height(Fill);
        row![upright_line(), panel.style(theme::fill(color::PANEL))]
    });
    row![main, panel].into()
}

fn id(addon: &Addon) -> Id {
    Id { kind: addon.kind, file: addon.file.clone() }
}

fn card<'a>(state: &'a State, addon: &'a Addon) -> Element<'a, Message> {
    let preview = addon.preview.as_deref();
    let picture = preview.and_then(|path| state.images.ready(path, Quality::Thumbnail));
    let message = Message::Addons(Change::Select(Some(id(addon))));
    let selected = state.addons.selected.as_ref() == Some(&id(addon));
    let warning =
        addon.family.is_none().then(|| icon(Icon::CircleQuestionMark, 14.0).color(color::ACCENT));
    let family = addon.family.as_ref();
    let family = family.map_or("model not known".into(), |family| plain(family.name(), 40));
    let about = format!("{} · {family}", kind_name(addon.kind));
    let text = column![
        elide(plain(&addon.name, 80), size::BODY, color::TEXT),
        row![warning, elide(about, size::CAPTION, color::TEXT_MUTED)]
            .spacing(space::XS)
            .align_y(Alignment::Center),
    ];
    let content = column![
        container(cover(picture, kind_symbol(addon.kind))).height(Fill),
        container(text.spacing(2)).padding([0.0, space::S]).center_y(CELLS.footer - space::S),
    ];
    let content = container(content).padding(space::XS);
    let tile = tile(content, selected, message.clone()).width(Fill).height(Fill);
    let heart = addon.favourite.then(|| {
        let heart = container(icon(Icon::Heart, 14.0).color(color::ACCENT));
        let heart = heart.padding(space::XS + 1.0).style(theme::tooltip);
        container(heart).align_right(Fill).padding(space::S)
    });
    stack![Focus::press(tile, Some(message)), heart].into()
}

fn details<'a>(state: &'a State, addon: &'a Addon) -> Element<'a, Message> {
    let preview = addon.preview.as_deref();
    let picture = preview.and_then(|path| state.images.best(path));
    let picture = picture.map(|_| container(cover(picture, Icon::Image)).height(200));
    let (kind, help) = if addon.favourite {
        (Kind::On, "Remove from favourites")
    } else {
        (Kind::Ghost, "Add to favourites")
    };
    let favourite = Some(Message::Addons(Change::Favourite(id(addon))));
    let close = Some(Message::Addons(Change::Select(None)));
    let header = row![
        subtitle(kind_name(addon.kind)).width(Fill),
        icon_button(kind, Icon::Heart, help, favourite),
        icon_button(Kind::Ghost, Icon::X, "Close", close),
    ]
    .align_y(Alignment::Center);
    let question = addon.family.is_none().then(|| ask_family(addon));
    let content =
        column![header, picture, question, form(state, addon), facts(addon), buttons(addon)];
    scroll(container(content.spacing(space::L)).padding(space::L)).height(Fill).into()
}

/// Families that make sense for this kind.
fn families(kind: AddonKind) -> impl Iterator<Item = Family> {
    let fits = move |family: &Family| kind == AddonKind::Lora || family.is_sdxl();
    Family::USABLE.into_iter().filter(fits)
}

fn ask_family<'a>(addon: &Addon) -> Element<'a, Message> {
    let buttons = families(addon.kind).map(|family| {
        let name = family.name().to_owned();
        let choose = Message::Addons(Change::Family(family));
        action(Kind::Secondary, name, Some(choose)).height(30.0).into()
    });
    let content = column![
        body("Which model is it made for?"),
        soft("localpipe could not tell from the file. The page you got it from says so."),
        row(buttons).spacing(space::S).wrap().vertical_spacing(space::S),
    ];
    container(content.spacing(space::M)).padding(space::M).width(Fill).style(theme::hint).into()
}

fn form<'a>(state: &'a State, addon: &'a Addon) -> Option<Element<'a, Message>> {
    fn named<'a>(name: &'a str, control: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
        column![label(name), control.into()].spacing(space::XS + 2.0).into()
    }
    let draft = state.addons.draft.as_ref()?;
    let name = field("Name", &draft.name, |text| Message::Addons(Change::Name(text)));
    let shown = draft.family.as_ref().map_or("Not known".into(), |f| plain(f.name(), 40));
    let family = addon.family.is_some().then(|| {
        let choices = dropdown(state, Menu::AddonFamily, shown, 240.0, || {
            let choice = |family: Family| {
                let selected = draft.family.as_ref() == Some(&family);
                let name = family.name().to_owned();
                (name, selected, Message::Addons(Change::Family(family)))
            };
            families(addon.kind).map(choice).collect()
        });
        named("Made for", choices)
    });
    let is_lora = addon.kind == AddonKind::Lora;
    let words = is_lora.then(|| {
        let words = field("Words, separated by commas", &draft.words, |text| {
            Message::Addons(Change::Words(text))
        });
        named("Trigger words", words)
    });
    let strength = is_lora.then(|| {
        let slider = slide(LORA_STRENGTH, draft.strength, 5, |value| {
            Message::Addons(Change::Strength(value))
        });
        let value = format!("{:.2}", f64::from(draft.strength) / 100.0);
        let header = row![label("Strength to start with"), gap(), caption(value)];
        column![header.align_y(Alignment::Center), slider].spacing(space::XS + 2.0)
    });
    let save = state.addons.has_changes().then(|| {
        row![
            action(Kind::Primary, "Save", Some(Message::Addons(Change::Save))).height(32.0),
            action(Kind::Ghost, "Discard", Some(Message::Addons(Change::Discard))).height(32.0),
        ]
        .spacing(space::S)
    });
    let content = column![named("Name", name), family, words, strength, save];
    Some(content.spacing(space::M).into())
}

fn facts(addon: &Addon) -> Element<'_, Message> {
    let fact = |name, value: String| -> Element<'_, Message> {
        row![caption(name).width(72), caption(value).color(color::TEXT_SOFT).width(Fill)]
            .spacing(space::S)
            .into()
    };
    let mut facts: Vec<Element<_>> = vec![line()];
    if !addon.version.is_empty() {
        facts.push(fact("Version", plain(&addon.version, 60)));
    }
    facts.push(fact("Size", format::bytes(addon.size)));
    facts.push(fact("File", plain(&addon.file, 120)));
    facts.push(fact("Licence", sell(addon.sell_images).into()));
    if let Some(source) = &addon.source {
        facts.push(fact("From", plain(&source.host, 60)));
    }
    if addon.from_catalog {
        let text = "Belongs to a model in the catalogue. Delete it on the Models page.";
        facts.push(note(Icon::Info, color::TEXT_SOFT, text));
    }
    column(facts).spacing(space::S).into()
}

fn buttons<'a>(addon: &Addon) -> Element<'a, Message> {
    let identify = Command::IdentifyAddon { kind: addon.kind, file: addon.file.clone() };
    let page = addon.source.as_ref().map(|source| {
        action(Kind::Secondary, "Open its page", Some(Message::OpenPage(source.page())))
            .icon(Icon::ExternalLink)
            .wide()
            .height(32.0)
    });
    let identify = action(Kind::Secondary, "Look it up online", Some(Message::Send(identify)))
        .icon(Icon::Search)
        .wide()
        .height(32.0);
    let delete = (!addon.from_catalog).then(|| {
        let ask = Message::Open(Dialog::DeleteAddon(id(addon)));
        action(Kind::Danger, "Delete", Some(ask)).icon(Icon::Trash2).wide().height(32.0)
    });
    let badge = addon.adult.then(|| badge("Rated as adult content"));
    column![badge, page, identify, delete].spacing(space::S).into()
}
