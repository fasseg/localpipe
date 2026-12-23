//! Search results from the sites in the settings.
//!
//! All names and texts come from strangers. `state::online` has already shortened them.

use iced::widget::{Space, column, container, row, stack};
use iced::{Alignment, Element, Fill, FillPortion};
use lp_core::api::{Command, ModelState};
use lp_core::online::OnlineSort;
use lp_core::{AddonKind, OnlineModel, OnlineVersion};
use lucide_icons::Icon;

use super::{PANEL_WIDTH, kind_name, kind_symbol, sell};
use crate::format;
use crate::state::addons::Message as Page;
use crate::state::images::Key;
use crate::state::load::cover as cover_of;
use crate::state::online::{CELLS, Families, Message as Change, Online, Status};
use crate::state::{List, Menu, Message, State};
use crate::theme::{self, color, size, space};
use crate::view::{download, dropdown, line, list_id, upright_line};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Gallery, Kind, action, badge, body, caption, chip, cover, elide, field, gallery, icon,
    icon_button, label, message, note, scroll, segmented, soft, spinner, subtitle, tile,
};

const SORTS: [(OnlineSort, &str); 3] = [
    (OnlineSort::MostDownloaded, "Most downloaded"),
    (OnlineSort::HighestRated, "Highest rated"),
    (OnlineSort::Newest, "Newest"),
];

fn send(change: Change) -> Message {
    Message::Addons(Page::Online(change))
}

pub fn view(state: &State) -> Element<'_, Message> {
    if state.hosts.searched().next().is_none() {
        let settings = Some(Message::Go(crate::state::Page::Settings));
        let content = message(
            icon(Icon::Globe, 32.0).color(color::TEXT_MUTED).into(),
            "No site to search",
            "All sites are switched off. Switch one on in the settings to search for models.",
        )
        .push(Space::new().height(space::S))
        .push(action(Kind::Secondary, "Open settings", settings).icon(Icon::Settings));
        return container(content).center(Fill).into();
    }
    let main = column![search(state), results(state)].width(Fill);
    let panel = state.addons.online.open().map(|(model, version)| {
        let panel = container(details(state, model, version)).width(PANEL_WIDTH).height(Fill);
        row![upright_line(), panel.style(theme::fill(color::PANEL))]
    });
    row![main, panel].into()
}

fn search(state: &State) -> Element<'_, Message> {
    let online = &state.addons.online;
    let text = field("Search words", &online.text, |text| send(Change::Text(text)))
        .on_submit(send(Change::Search));
    let link = field("Or paste a link", &online.link, |text| send(Change::Link(text)))
        .on_submit(send(Change::OpenLink));
    let ready = !online.link.trim().is_empty();
    let open = ready.then(|| send(Change::OpenLink));
    let first = row![
        container(text).width(FillPortion(3)),
        action(Kind::Primary, "Search", Some(send(Change::Search))).icon(Icon::Search).height(34.0),
        container(link).width(FillPortion(2)),
        icon_button(Kind::Secondary, Icon::ArrowRight, "Open this link", open),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);

    let kind = |name, kind| (None, name, online.kind() == kind, send(Change::Kind(kind)));
    let kinds = segmented(
        [kind("LoRAs", AddonKind::Lora), kind("Checkpoints", AddonKind::Checkpoint)],
        false,
    );
    let chosen = online.families(&state.current_family());
    let name = chosen.name().to_owned();
    let families = dropdown(state, Menu::OnlineFamily, name, 220.0, || {
        let suits = Families::ALL.into_iter().filter(|families| families.suits(online.kind()));
        let choice = |families: Families| {
            let selected = families == chosen;
            (families.name().to_owned(), selected, send(Change::Families(families)))
        };
        suits.map(choice).collect()
    });
    let sort = SORTS.iter().find(|(sort, _)| *sort == online.sort).map_or("", |(_, name)| name);
    let sort = dropdown(state, Menu::OnlineSort, sort, 200.0, || {
        let choice = |(sort, name): (OnlineSort, &str)| {
            (name.to_owned(), online.sort == sort, send(Change::Sort(sort)))
        };
        SORTS.into_iter().map(choice).collect()
    });
    let several = state.hosts.searched().nth(1).is_some();
    let hosts = several.then(|| {
        let name = online.host.clone().unwrap_or("All sites".into());
        let hosts = dropdown(state, Menu::OnlineHost, name, 240.0, || {
            let all = ("All sites".to_owned(), online.host.is_none(), send(Change::Host(None)));
            let hosts = state.hosts.searched().map(|host| {
                let selected = online.host.as_deref() == Some(host);
                (host.to_owned(), selected, send(Change::Host(Some(host.to_owned()))))
            });
            std::iter::once(all).chain(hosts).collect()
        });
        container(hosts).width(Fill).max_width(180)
    });
    let second = row![
        kinds,
        container(families).width(Fill).max_width(180),
        container(sort).width(Fill).max_width(180),
        hosts
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    container(column![first, second].spacing(space::S)).padding([space::M, space::L]).into()
}

fn results(state: &State) -> Element<'_, Message> {
    fn centred<'a>(content: iced::widget::Column<'a, Message>) -> Element<'a, Message> {
        container(content).center(Fill).padding(space::XL).into()
    }
    let online = &state.addons.online;
    let searching = || spinner(28.0, color::TEXT_SOFT);
    match &online.status {
        Status::Idle => {
            return centred(message(
                icon(Icon::Globe, 32.0).color(color::TEXT_MUTED).into(),
                "Find styles, characters and models",
                "Enter a word, or search without one to see what is popular. Nothing is sent \
                 before you search.",
            ));
        }
        Status::Searching => {
            return centred(message(searching(), "Searching", "This takes a few seconds."));
        }
        // Everything so far was hidden, so the next page is loaded without asking.
        Status::LoadingMore if online.models.is_empty() => {
            let text = "Most results so far are hidden because of their adult rating.";
            return centred(message(searching(), "Searching further", text));
        }
        Status::Failed(problem) if online.models.is_empty() => {
            let again = action(Kind::Secondary, "Search again", Some(send(Change::Search)));
            let content = message(
                icon(Icon::CloudOff, 32.0).color(color::TEXT_MUTED).into(),
                "The search did not work",
                problem,
            );
            return centred(
                content.push(Space::new().height(space::S)).push(again.icon(Icon::RotateCcw)),
            );
        }
        _ => {}
    }
    if online.models.is_empty() {
        let text = match (online.problems.first(), online.hidden) {
            (Some((host, problem)), _) => format!("{host}: {problem}"),
            (None, 0) => "Try other words or another model family.".into(),
            (None, hidden) => format!(
                "{hidden} results are hidden because of their adult rating. You can change that \
                 in the settings."
            ),
        };
        let symbol = icon(Icon::SearchX, 32.0).color(color::TEXT_MUTED);
        let more = online.next.is_some().then(|| {
            action(Kind::Secondary, "Search further", Some(send(Change::More))).height(32.0)
        });
        let content = message(symbol.into(), "Nothing found", text);
        return centred(content.push(more));
    }
    let settings = Gallery {
        id: list_id(List::Online),
        grid: online.grid,
        cells: CELLS,
        count: online.models.len(),
        on_scroll: |offset| send(Change::Scrolled(offset)),
        on_resize: |area| send(Change::Resized(area)),
        end: Some(end(online)),
    };
    gallery(settings, |index| card(state, index, &online.models[index]))
}

/// Below the last result.
fn end(online: &Online) -> Element<'_, Message> {
    let more: Option<Element<_>> = match &online.status {
        Status::LoadingMore => Some(spinner(20.0, color::TEXT_SOFT)),
        Status::Failed(problem) => {
            let again = action(Kind::Secondary, "Try again", Some(send(Change::More)));
            let content = column![soft(problem), again.icon(Icon::RotateCcw).height(32.0)];
            Some(content.spacing(space::S).align_x(Alignment::Center).into())
        }
        _ => online.next.is_some().then(|| {
            action(Kind::Secondary, "Load more", Some(send(Change::More))).height(32.0).into()
        }),
    };
    let hidden = (online.hidden > 0).then(|| {
        caption(format!("{} results hidden because of their adult rating", online.hidden))
    });
    let problems = online.problems.iter().map(|(host, problem)| {
        caption(format!("{host}: {problem}")).align_x(Alignment::Center).into()
    });
    let content = column![more, hidden].extend(problems).spacing(space::M);
    container(content.align_x(Alignment::Center)).center_x(Fill).padding(space::L).into()
}

fn card<'a>(state: &'a State, index: usize, model: &'a OnlineModel) -> Element<'a, Message> {
    let picture = cover_of(model).and_then(|url| state.images.picture(&Key::Web(url.to_owned())));
    let selected = state.addons.online.selected == Some(index);
    let message = send(Change::Select(index));
    let family = model.versions.first().map_or("", |version| version.family.name());
    let about = row![
        container(elide(family, size::CAPTION, color::TEXT_MUTED)).width(Fill),
        icon(Icon::Download, size::CAPTION).color(color::TEXT_MUTED),
        caption(format::count(model.downloads)),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center);
    let text = column![elide(&model.name, size::BODY, color::TEXT), about].spacing(2);
    let content = column![
        container(cover(picture, kind_symbol(model.kind))).height(Fill),
        container(text).padding([0.0, space::S]).center_y(CELLS.footer - space::S),
    ];
    let content = container(content).padding(space::XS);
    let tile = tile(content, selected, message.clone()).width(Fill).height(Fill);
    let installed = model.versions.iter().any(|v| state.addons.is_installed(&v.sha256));
    let mark = installed.then(|| {
        let content = row![
            icon(Icon::Check, size::CAPTION).color(color::ACCENT),
            caption("Installed").color(color::TEXT)
        ];
        let content = content.spacing(space::XS).align_y(Alignment::Center);
        let mark = container(content).padding([2.0, space::S]).style(theme::tooltip);
        container(mark).padding(space::S)
    });
    stack![Focus::press(tile, Some(message)), mark].into()
}

fn details<'a>(
    state: &'a State,
    model: &'a OnlineModel,
    version: &'a OnlineVersion,
) -> Element<'a, Message> {
    let online = &state.addons.online;
    let image = version.previews.first();
    let picture = image.and_then(|image| state.images.picture(&Key::Web(image.url.clone())));
    let picture = image.map(|_| container(cover(picture, Icon::Image)).height(220));
    let close = icon_button(Kind::Ghost, Icon::X, "Close", Some(send(Change::Close)));
    let creator = model.creator.as_ref().map(|name| caption(format!("by {name}")));
    let header = row![column![subtitle(&model.name), creator].spacing(2).width(Fill), close];

    let versions = (model.versions.len() > 1).then(|| {
        let choices = dropdown(state, Menu::OnlineVersion, &version.name, 290.0, || {
            let choice = |(index, version): (usize, &OnlineVersion)| {
                let selected = index == online.version;
                (version.name.clone(), selected, send(Change::Version(index)))
            };
            model.versions.iter().enumerate().map(choice).collect()
        });
        column![label("Version"), choices].spacing(space::XS + 2.0)
    });
    let fact = |name: &'static str, value: String| -> Element<'a, Message> {
        row![caption(name).width(76), caption(value).color(color::TEXT_SOFT).width(Fill)]
            .spacing(space::S)
            .into()
    };
    let facts = column([
        fact("Kind", kind_name(model.kind).into()),
        fact("Made for", version.family.name().to_owned()),
        fact("Size", format::bytes(version.size)),
        fact("Downloads", format::count(model.downloads)),
        fact("Licence", sell(model.sell_images).into()),
        fact("Site", model.host.clone()),
    ])
    .spacing(space::XS + 2.0);
    let words = (!version.trigger_words.is_empty()).then(|| {
        let words = version
            .trigger_words
            .iter()
            .map(|word| chip(format::plain(word, 36), Some(Message::Copy(word.clone()))));
        let words = row(words).spacing(space::XS).wrap().vertical_spacing(space::XS);
        column![label("Trigger words"), words].spacing(space::XS + 2.0)
    });
    let about = (!model.description.is_empty()).then(|| {
        let text = soft(&model.description).line_height(1.45);
        let text = text.wrapping(iced::widget::text::Wrapping::WordOrGlyph);
        column![label("Description"), text].spacing(space::XS + 2.0)
    });
    let adult = model.adult.then(|| badge("Rated as adult content"));
    let page = Message::OpenPage(model.source(version).page());
    let content = column![
        header,
        picture,
        adult,
        versions,
        get(state, model, version),
        // The explanation of a paid version has its own button for this.
        (!version.paid || state.hosts.has_key(&model.host)).then(|| {
            action(Kind::Secondary, "Open its page", Some(page))
                .icon(Icon::ExternalLink)
                .height(32.0)
        }),
        line(),
        facts,
        words,
        about,
    ];
    scroll(container(content.spacing(space::M)).padding(space::L)).height(Fill).into()
}

/// Everything about downloading the chosen version.
fn get<'a>(
    state: &'a State,
    model: &'a OnlineModel,
    version: &'a OnlineVersion,
) -> Element<'a, Message> {
    if state.addons.is_installed(&version.sha256) {
        let content = row![icon(Icon::Check, size::ICON).color(color::ACCENT), body("Installed")];
        return content.spacing(space::S).align_y(Alignment::Center).into();
    }
    let source = model.source(version);
    let lacks_key = !state.hosts.has_key(&model.host);
    let enter = |kind| {
        action(kind, "Enter key", Some(Message::EnterKey(model.host.clone())))
            .icon(Icon::KeyRound)
            .height(32.0)
    };
    if version.paid && lacks_key {
        let page = Some(Message::OpenPage(source.page()));
        let text = "This version has to be paid for on its page. If you have bought it, save \
                    your API key to download it here.";
        let page = action(Kind::Secondary, "Open page", page).icon(Icon::ExternalLink);
        let buttons = row![page.height(32.0), enter(Kind::Secondary)].spacing(space::S);
        let content = column![soft(text), buttons].spacing(space::M);
        return container(content).padding(space::M).width(Fill).style(theme::hint).into();
    }
    let current = state.addons.downloads.get(&source).unwrap_or(&ModelState::Missing);
    // The engine's message says so if a key could help.
    let refused = matches!(current, ModelState::Failed { message } if message.contains("API key"));
    let start = |label, symbol| {
        let kind = if refused && lacks_key { Kind::Secondary } else { Kind::Primary };
        action(kind, label, Some(Message::DownloadOpen)).icon(symbol).wide()
    };
    let cancel = || {
        let cancel = Message::Send(Command::CancelAddon(source.clone()));
        icon_button(Kind::Ghost, Icon::X, "Cancel and delete what was loaded", Some(cancel))
    };
    let buttons = match current {
        ModelState::Missing | ModelState::Installed => row![start("Download", Icon::Download)],
        ModelState::Paused { .. } => row![start("Resume", Icon::Play), cancel()],
        ModelState::Failed { .. } => row![start("Try again", Icon::RotateCcw), cancel()],
        ModelState::Waiting | ModelState::Downloading { .. } => {
            let pause = Some(Message::Send(Command::PauseAddon(source.clone())));
            row![action(Kind::Secondary, "Pause", pause).icon(Icon::Pause).wide(), cancel()]
        }
        ModelState::Verifying => row![],
    };
    let idle = matches!(current, ModelState::Missing | ModelState::Paused { .. });
    let key: Option<Element<_>> = if refused {
        let label = if lacks_key { "Enter key" } else { "Change key" };
        let kind = if lacks_key { Kind::Primary } else { Kind::Secondary };
        let enter = Message::EnterKey(model.host.clone());
        Some(action(kind, label, Some(enter)).icon(Icon::KeyRound).wide().into())
    } else if idle && lacks_key {
        let text = "Many newer files need a free API key.";
        let hint = note(Icon::KeyRound, color::TEXT_MUTED, text);
        let hint = row![hint, enter(Kind::Secondary)];
        Some(hint.spacing(space::S).align_y(Alignment::Center).into())
    } else {
        None
    };
    let paid = version.paid.then(|| caption("Works only if you have bought it on its page."));
    let buttons = buttons.spacing(space::S).align_y(Alignment::Center);
    let (first, second) =
        if refused { (key, Some(buttons.into())) } else { (Some(buttons.into()), key) };
    column![download::status(current), first, paid, second].spacing(space::S).into()
}
