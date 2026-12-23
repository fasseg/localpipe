//! The sites that offer models, and their keys.

use iced::widget::{column, container, row, toggler};
use iced::{Alignment, Element, Fill};
use lp_core::{HostInfo, Secret, Settings};
use lucide_icons::Icon;

use super::{card, row_of, switch};
use crate::state::hosts::Message as Change;
use crate::state::{Dialog, Message, State};
use crate::theme::{self, color, size, space};
use crate::view::KEY_FIELD;
use crate::widgets::focus::Focus;
use crate::widgets::{Kind, action, badge, body, field, icon, icon_button, label, soft, spinner};

pub fn view(state: &State) -> Element<'_, Message> {
    let hosts = &state.hosts.list;
    let sites = hosts.iter().filter(|host| host.searchable);
    let mut rows: Vec<Element<_>> = sites.map(|host| site(state, host)).collect();
    rows.push(add(state));
    let settings = &state.settings;
    rows.push(row_of(
        "Show adult content in search",
        "Results that their site rates as adult content are hidden while this is off.",
        false,
        switch(settings.show_adult, |show_adult| Settings { show_adult, ..settings.clone() }),
    ));
    let sites = card(
        "Finding models online",
        Some("These sites are only contacted when you search, download or look something up."),
        rows,
    );
    let logins = hosts.iter().filter(|host| !host.searchable);
    let logins: Vec<Element<_>> = logins.map(|host| site(state, host)).collect();
    let logins = (!logins.is_empty()).then(|| {
        let about = "Only for models that are marked as needing a login. All others download \
                     without a key.";
        card("Login for models", Some(about), logins)
    });
    column![sites, logins].spacing(space::L).into()
}

/// Where a person gets a key for this site.
fn key_page(host: &HostInfo) -> Option<String> {
    let path = match (host.searchable, host.built_in) {
        (false, _) => "settings/tokens",
        (true, true) => "user/account",
        // Other sites may have it anywhere.
        (true, false) => return None,
    };
    Some(format!("https://{}/{path}", host.host))
}

fn site<'a>(state: &'a State, host: &'a HostInfo) -> Element<'a, Message> {
    let editing = state.hosts.editing.as_deref() == Some(&host.host);
    let edit = Some(Message::Hosts(Change::EditKey(Some(host.host.clone()))));
    let key: Element<_> = if host.has_key {
        let delete = Some(Message::Hosts(Change::DeleteKey(host.host.clone())));
        row![
            icon(Icon::KeyRound, 14.0).color(color::ACCENT),
            soft("Key saved"),
            action(Kind::Ghost, "Change", edit).height(30.0),
            icon_button(Kind::Ghost, Icon::Trash2, "Delete this key", delete),
        ]
        .spacing(space::S)
        .align_y(Alignment::Center)
        .into()
    } else {
        action(Kind::Ghost, "Add key", edit).icon(Icon::KeyRound).height(30.0).into()
    };
    let own = !host.built_in && host.searchable;
    let remove = own.then(|| {
        let ask = Message::Open(Dialog::RemoveHost(host.host.clone()));
        icon_button(Kind::Ghost, Icon::X, "Remove this site", Some(ask))
    });
    let toggle = host.searchable.then(|| {
        let message = Message::ToggleHost(host.host.clone());
        let press = message.clone();
        let toggle = toggler(host.enabled)
            .on_toggle(move |_| press.clone())
            .size(22)
            .style(theme::toggler_style);
        Focus::press(toggle, Some(message)).radius(11.0)
    });
    let name = row![body(&host.host), own.then(|| badge("Added by you"))]
        .spacing(space::M)
        .align_y(Alignment::Center);
    let header = row![container(name).width(Fill), (!editing).then_some(key), remove, toggle]
        .spacing(space::M)
        .align_y(Alignment::Center);
    let form = editing.then(|| key_form(state, host));
    column![header, form].spacing(space::M).into()
}

fn key_form<'a>(state: &'a State, host: &'a HostInfo) -> Element<'a, Message> {
    let typed = state.hosts.key.text();
    let save = Message::Hosts(Change::SaveKey);
    let input = field("Paste the key here", typed, |key| Message::Hosts(Change::Key(Secret(key))))
        .secure(true)
        .id(KEY_FIELD)
        .on_submit(save.clone());
    let ready = (!typed.trim().is_empty()).then_some(save);
    let fields = row![
        input,
        action(Kind::Primary, "Save", ready).height(34.0),
        action(Kind::Ghost, "Cancel", Some(Message::Hosts(Change::EditKey(None)))).height(34.0),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);
    let about = if host.searchable {
        "Sign in on the site, open your account settings and create an API key. It is free. The \
         key stays on this computer and is only sent to this site."
    } else {
        "Sign in on Hugging Face and create an access token of the type Read, which is enough. \
         It is free. The key stays on this computer and is only sent to Hugging Face."
    };
    let page = key_page(host).map(|page| {
        action(Kind::Secondary, "Get a key", Some(Message::OpenPage(page)))
            .icon(Icon::ExternalLink)
            .height(32.0)
    });
    let content = column![soft(about), fields, page].spacing(space::M);
    container(content).padding(space::M).width(Fill).style(theme::well).into()
}

fn add(state: &State) -> Element<'_, Message> {
    let hosts = &state.hosts;
    if !hosts.adding {
        let open = Some(Message::Hosts(Change::ShowAdd(true)));
        return action(Kind::Secondary, "Add a site", open).icon(Icon::Plus).height(32.0).into();
    }
    let checking = hosts.checking.is_some();
    let submit = Message::Hosts(Change::Add);
    let name =
        field("models.example.org", &hosts.new_host, |text| Message::Hosts(Change::NewHost(text)))
            .on_submit(submit.clone());
    let key = field("Only if the site needs one", hosts.new_key.text(), |key| {
        Message::Hosts(Change::NewKey(Secret(key)))
    })
    .secure(true)
    .on_submit(submit.clone());
    let named = |name, control| column![label(name), control].spacing(space::XS + 2.0).width(Fill);
    let ready = (!checking && !hosts.new_host.trim().is_empty()).then_some(submit);
    let status: Option<Element<_>> = if checking {
        let content = row![spinner(14.0, color::TEXT_SOFT), soft("Checking the site")];
        Some(content.spacing(space::S).align_y(Alignment::Center).into())
    } else {
        hosts.error.as_ref().map(|error| {
            let symbol = icon(Icon::CircleAlert, size::ICON).color(color::DANGER);
            let text = soft(crate::format::plain(error, 300)).width(Fill);
            row![symbol, text].spacing(space::S).into()
        })
    };
    let close = Some(Message::Hosts(Change::ShowAdd(false)));
    let content = column![
        soft("Works with sites that offer the same interface as Civitai."),
        row![named("Address", name), named("Key", key)].spacing(space::M),
        status,
        row![
            action(Kind::Primary, "Add site", ready).height(34.0),
            action(Kind::Ghost, "Cancel", close).height(34.0),
        ]
        .spacing(space::S),
    ];
    container(content.spacing(space::M)).padding(space::M).width(Fill).style(theme::well).into()
}
