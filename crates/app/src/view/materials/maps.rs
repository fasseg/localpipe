//! Step 2: how the surface reflects light, worked out from the texture.

use iced::widget::{column, container};
use iced::{Element, Fill};

use super::{edit, setting};
use crate::state::materials::{Detail, Message as Edit};
use crate::state::{Message, State};
use crate::theme::{color, space};
use crate::widgets::focus::Focus;
use crate::widgets::{body, caption, soft, tile};

fn about(detail: Detail) -> &'static str {
    match detail {
        Detail::Single => "1024 × 1024. Keeps the texture exactly as it is.",
        Detail::Double => "2048 × 2048. Adds fine detail for surfaces that are seen up close.",
    }
}

pub fn view(state: &State) -> Element<'_, Message> {
    let current = state.materials.detail;
    let sizes = Detail::ALL.map(|detail| {
        let selected = detail == current;
        let shade = if selected { color::TEXT } else { color::TEXT_SOFT };
        let text = column![
            body(detail.name()).color(shade),
            caption(about(detail)),
            caption(detail.time()),
        ];
        let message = edit(Edit::Detail(detail));
        let content = container(text.spacing(2)).padding([10.0, space::M]);
        let tile = tile(content.width(Fill), selected, message.clone()).width(Fill);
        Focus::press(tile, Some(message)).into()
    });
    let what = "Works out from the colours where the surface is raised, rough or shaded. With these \
                maps, light plays on it as on the real thing.";
    column![soft(what), setting("Size", None, column(sizes).spacing(space::S))]
        .spacing(space::L)
        .into()
}
