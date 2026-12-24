//! Navigation, engine control and graphics memory.

use iced::widget::{Space, button, column, container, row};
use iced::{Alignment, Color, Element, Fill, Shadow, border};
use lp_core::api::{Command, EngineState};
use lucide_icons::Icon;

use super::upright_line;
use crate::format;
use crate::state::{Dialog, Message, Page, State};
use crate::theme::{self, color, radius, space};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, caption, dot, gap, icon, icon_button, level, spinner, subtitle, tip_above,
};

const WIDTH: f32 = 216.0;

pub fn view(state: &State) -> Element<'_, Message> {
    let brand = row![icon(Icon::Aperture, 20.0).color(color::ACCENT), subtitle("localpipe")]
        .spacing(space::M)
        .align_y(Alignment::Center);
    let pages = Page::ALL.iter().enumerate().map(|(index, page)| {
        let (symbol, name) = match page {
            Page::Create => (Icon::WandSparkles, "Create"),
            Page::Studio => (Icon::Box, "3D"),
            Page::Materials => (Icon::SwatchBook, "Materials"),
            Page::Library => (Icon::Images, "Library"),
            Page::Addons => (Icon::Puzzle, "LoRAs"),
            Page::Models => (Icon::Boxes, "Models"),
            Page::Settings => (Icon::Settings, "Settings"),
        };
        let news = *page == Page::Addons && !state.training.news.is_empty();
        nav_item(symbol, name, index + 1, state.page == *page, news, Message::Go(*page))
    });
    let content = column![
        container(brand).padding([space::S, space::M]),
        column(pages).spacing(space::XS),
        Space::new().height(Fill),
        engine(state),
    ]
    .spacing(space::M);
    let panel = container(content)
        .width(WIDTH)
        .height(Fill)
        .padding(space::M)
        .style(theme::fill(color::PANEL));
    row![panel, upright_line()].into()
}

fn nav_item<'a>(
    symbol: Icon,
    name: &'a str,
    number: usize,
    selected: bool,
    news: bool,
    message: Message,
) -> Element<'a, Message> {
    let symbol = icon(symbol, 18.0).color_maybe(selected.then_some(color::ACCENT));
    let shortcut = caption(format!("Ctrl {number}"));
    let news = news.then(|| tip_above(dot(color::ACCENT), "A training has ended"));
    let content = row![symbol, body(name), news, gap(), shortcut]
        .spacing(space::M)
        .align_y(Alignment::Center);
    let button = button(container(content).center_y(Fill))
        .width(Fill)
        .height(40)
        .padding([0.0, space::M])
        .on_press(message.clone())
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = match (selected, hovered) {
                (true, _) => color::CONTROL,
                (_, true) => color::CARD,
                _ => Color::TRANSPARENT,
            };
            button::Style {
                background: Some(background.into()),
                text_color: if selected || hovered { color::TEXT } else { color::TEXT_SOFT },
                border: border::rounded(radius::M),
                shadow: Shadow::default(),
                snap: true,
            }
        });
    Focus::press(button, Some(message)).into()
}

fn engine(state: &State) -> Element<'_, Message> {
    use EngineState::*;
    let busy = || spinner(12.0, color::TEXT_SOFT);
    let (light, status): (Element<_>, _) = match &state.engine {
        Ready => (dot(color::ACCENT), "Ready"),
        NotInstalled | Stopped => (dot(color::TEXT_DISABLED), "Stopped"),
        Starting => (busy(), "Starting"),
        Restarting { .. } => (busy(), "Restarting"),
        Stopping => (busy(), "Stopping"),
        Failed { .. } => (dot(color::DANGER), "Failed"),
    };
    let on = matches!(state.engine, Ready | Starting | Restarting { .. });
    let power = if on || state.engine == Stopping {
        let stop = on.then_some(Message::StopEngine);
        icon_button(Kind::Ghost, Icon::CircleStop, "Stop the engine", stop)
    } else {
        let start = Some(Message::Send(Command::StartEngine));
        icon_button(Kind::Ghost, Icon::Play, "Start the engine", start)
    };
    let restart = on.then_some(Message::RestartEngine);
    let restart = icon_button(Kind::Ghost, Icon::RotateCw, "Restart the engine", restart);
    let status = row![container(light).center_x(12), body(status)]
        .spacing(space::S)
        .align_y(Alignment::Center);
    let header = row![column![caption("Engine"), status].spacing(2), gap(), power, restart]
        .align_y(Alignment::Center);

    let trouble: Option<Element<_>> = match &state.engine {
        Failed { .. } => {
            let open = Message::Open(Dialog::EngineFailure);
            Some(action(Kind::Danger, "What happened?", Some(open)).wide().height(32.0).into())
        }
        Restarting { attempt } => {
            Some(caption(format!("It crashed. Restart attempt {attempt}.")).into())
        }
        _ => None,
    };

    let memory = state.vram.map(|vram| {
        let numbers = format!("{} of {} GB", format::gib(vram.used), format::gib(vram.total));
        let idle = state.engine == Ready && state.jobs.on_engine().is_none();
        let free = icon_button(
            Kind::Ghost,
            Icon::Eraser,
            "Free graphics memory. Unloads the models, for example before you play a game.",
            idle.then_some(Message::Send(Command::FreeVram)),
        );
        let labels = column![caption("Graphics memory"), body(numbers)].spacing(2);
        column![
            row![labels, gap(), free].align_y(Alignment::Center),
            level(vram.used as f32 / vram.total.max(1) as f32, color::TEXT_MUTED),
        ]
        .spacing(space::S)
    });

    let content = column![header, trouble, memory].spacing(space::M);
    container(content).padding(space::M).style(theme::card).into()
}
