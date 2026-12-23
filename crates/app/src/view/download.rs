//! How far a download is, and what it needs before it can start.

use iced::widget::{column, container, row};
use iced::{Alignment, Element, Fill};
use lp_core::Model;
use lp_core::api::ModelState;
use lp_core::online::CATALOG_HOST;
use lucide_icons::Icon;

use crate::format;
use crate::state::{Message, State};
use crate::theme::{self, color, size, space};
use crate::widgets::{Kind, action, body, busy_bar, caption, gap, icon, level, progress, soft};

/// Nothing if there is nothing going on.
pub fn status(current: &ModelState) -> Option<Element<'_, Message>> {
    let amount = |done, total| format!("{} of {}", format::bytes(done), format::bytes(total));
    let share = |done: u64, total: u64| done as f32 / total.max(1) as f32;
    let content = match current {
        ModelState::Missing | ModelState::Installed => return None,
        ModelState::Waiting => column![busy_bar(), caption("Waiting for another download")],
        ModelState::Verifying => column![busy_bar(), caption("Checking that every byte is right")],
        ModelState::Paused { done, total } => column![
            level(share(*done, *total), color::TEXT_MUTED),
            caption(format!("Paused at {}", amount(*done, *total)))
        ],
        ModelState::Downloading { done, total, bytes_per_second } => column![
            progress(share(*done, *total)),
            row![
                caption(format!(
                    "{} at {}/s",
                    amount(*done, *total),
                    format::bytes(*bytes_per_second)
                )),
                gap(),
                caption(format::time_left(*done, *total, *bytes_per_second)),
            ],
        ],
        ModelState::Failed { message } => {
            let symbol = icon(Icon::CircleAlert, size::ICON).color(color::DANGER);
            column![row![symbol, soft(message)].spacing(space::S).align_y(Alignment::Center)]
        }
    };
    Some(content.spacing(space::S).into())
}

/// For models whose licence has to be accepted on their page first: what to do, in order. Also
/// shown after a failure, because a missing licence or a wrong key is the most likely reason.
pub fn login<'a>(state: &State, model: &'a Model) -> Option<Element<'a, Message>> {
    let lacks_key = state.lacks_key(model);
    let refused = matches!(state.model_state(&model.id), ModelState::Failed { .. });
    let relevant = match state.model_state(&model.id) {
        ModelState::Missing | ModelState::Paused { .. } => lacks_key,
        ModelState::Failed { .. } => model.gated,
        _ => false,
    };
    if !relevant {
        return None;
    }
    let text = if refused && !lacks_key {
        "If the download was refused, check that you have accepted the licence with the account \
         that your key belongs to."
    } else {
        "This model needs a free login. Open its page and accept the licence, then save a \
         Hugging Face key here."
    };
    let page = Some(Message::OpenPage(model.page()));
    let key = Some(Message::EnterKey(CATALOG_HOST.into()));
    let key_label = if lacks_key { "Enter key" } else { "Change key" };
    let buttons = row![
        action(Kind::Secondary, "Open page", page).icon(Icon::ExternalLink).height(32.0),
        action(Kind::Secondary, key_label, key).icon(Icon::KeyRound).height(32.0),
    ];
    let content = column![soft(text), buttons.spacing(space::S)].spacing(space::M);
    let symbol = icon(Icon::KeyRound, size::ICON).color(color::TEXT_SOFT);
    Some(row![container(symbol).padding([1.0, 0.0]), content].spacing(space::M).into())
}

/// Models that are needed before anything can be made, with everything to get them.
pub fn needed<'a>(state: &'a State, needed: &[String]) -> Element<'a, Message> {
    let missing: Vec<&Model> =
        state.missing(needed).filter_map(|(id, _)| state.model(id)).collect();
    let is_busy = |model: &&&Model| {
        !matches!(state.model_state(&model.id), ModelState::Missing | ModelState::Installed)
    };
    let Some(model) = missing.iter().find(is_busy).or(missing.first()) else {
        return body("Ready").into();
    };
    let name = &model.name;
    let current = state.model_state(&model.id);
    let heading = match current {
        ModelState::Downloading { .. } => format!("Downloading {name}"),
        ModelState::Waiting => format!("Preparing {name}"),
        ModelState::Verifying => format!("Checking {name}"),
        ModelState::Paused { .. } => format!("The download of {name} is paused"),
        ModelState::Failed { .. } => format!("{name} could not be downloaded"),
        ModelState::Missing | ModelState::Installed => format!("{name} is needed first"),
    };
    let total = format::bytes(missing.iter().map(|model| model.total_size()).sum());
    let size = match missing.len() {
        1 => format!("A single download of {total}."),
        2 => format!("Together with one more model, a single download of {total}."),
        more => format!("Together with {} more models, a single download of {total}.", more - 1),
    };
    let label = match current {
        ModelState::Missing if missing.len() > 1 => "Download models",
        ModelState::Missing => "Download model",
        ModelState::Paused { .. } => "Resume download",
        _ => "Try again",
    };
    let login = login(state, model);
    let can_start = crate::state::can_download(current) && !state.lacks_key(model);
    let download = can_start.then(|| {
        action(Kind::Primary, label, Some(Message::DownloadMissing)).icon(Icon::Download).wide()
    });
    let explanation = (*current == ModelState::Missing).then(|| soft(size));
    let content = column![body(heading), explanation, status(current), login, download];
    container(content.spacing(space::S)).padding(space::M).width(Fill).style(theme::hint).into()
}
