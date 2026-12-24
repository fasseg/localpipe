//! Building blocks shared by all pages.

mod busy;
mod cover;
mod drawing;
mod elide;
pub mod focus;
mod gallery;
mod popover;
pub mod stage;

use std::time::Duration;

use iced::advanced::text::IntoFragment;
use iced::advanced::widget::Id;
use iced::keyboard::key::Named;
use iced::widget::{
    Space, button, column, container, progress_bar, row, scrollable, slider, text, text_input,
    tooltip,
};
use iced::{Alignment, Color, Element, Fill, Length, Padding, Shadow, Theme, border};
use lucide_icons::Icon;

pub use busy::{busy_bar, spinner};
pub use drawing::drawing;
pub use elide::elide;
use focus::Focus;
pub use gallery::{Gallery, gallery};
pub use popover::popover;

use crate::state::images::Picture;
use crate::theme::{self, color, radius, size, space};

pub const BAR_HEIGHT: f32 = 6.0;
const LOG_LIMIT: f32 = 200.0;

pub fn icon<'a>(icon: Icon, size: f32) -> text::Text<'a> {
    icon.widget().size(size).line_height(1.0)
}

pub fn title<'a>(content: impl IntoFragment<'a>) -> text::Text<'a> {
    text(content).size(size::TITLE)
}

pub fn subtitle<'a>(content: impl IntoFragment<'a>) -> text::Text<'a> {
    text(content).size(size::SUBTITLE)
}

pub fn body<'a>(content: impl IntoFragment<'a>) -> text::Text<'a> {
    text(content).size(size::BODY)
}

/// Explanations next to something more important.
pub fn soft<'a>(content: impl IntoFragment<'a>) -> text::Text<'a> {
    text(content).size(size::LABEL).color(color::TEXT_SOFT)
}

pub fn caption<'a>(content: impl IntoFragment<'a>) -> text::Text<'a> {
    text(content).size(size::CAPTION).color(color::TEXT_MUTED)
}

/// Name of a form field.
pub fn label<'a>(content: impl IntoFragment<'a>) -> text::Text<'a> {
    text(content).size(size::LABEL).color(color::TEXT_SOFT)
}

pub fn gap<'a>() -> Space {
    Space::new().width(Fill)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The one main action of a view.
    Primary,
    Secondary,
    /// Quiet, for repeated or minor actions.
    Ghost,
    Danger,
    /// A ghost button that is switched on.
    On,
}

fn button_style(kind: Kind, status: button::Status) -> button::Style {
    use button::Status::{Disabled, Hovered, Pressed};
    let (background, text) = match (kind, status) {
        (Kind::Ghost, Disabled) => (Color::TRANSPARENT, color::TEXT_DISABLED),
        (_, Disabled) => (color::CARD, color::TEXT_DISABLED),
        (Kind::Primary, Hovered) => (color::ACCENT_HOVER, color::ON_ACCENT),
        (Kind::Primary, Pressed) => (color::ACCENT_PRESSED, color::ON_ACCENT),
        (Kind::Primary, _) => (color::ACCENT, color::ON_ACCENT),
        (Kind::Secondary, Hovered) => (color::CONTROL_HOVER, color::TEXT),
        (Kind::Secondary, Pressed) => (color::CONTROL_PRESSED, color::TEXT),
        (Kind::Secondary, _) => (color::CONTROL, color::TEXT),
        (Kind::Ghost, Hovered) => (color::CONTROL_HOVER, color::TEXT),
        (Kind::Ghost, Pressed) => (color::CONTROL_PRESSED, color::TEXT),
        (Kind::Ghost, _) => (Color::TRANSPARENT, color::TEXT_SOFT),
        (Kind::Danger, Hovered) => (color::DANGER_FILL_HOVER, color::DANGER),
        (Kind::Danger, _) => (color::DANGER_FILL, color::DANGER),
        (Kind::On, Hovered) => (color::CONTROL_HOVER, color::ACCENT_HOVER),
        (Kind::On, _) => (color::CONTROL, color::ACCENT),
    };
    let outline = if kind == Kind::Secondary && status == Disabled {
        color::CONTROL
    } else {
        Color::TRANSPARENT
    };
    button::Style {
        background: Some(background.into()),
        text_color: text,
        border: border::rounded(radius::M).width(1).color(outline),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// A labelled button. Without a message it is disabled.
pub struct Action<'a, Message> {
    kind: Kind,
    icon: Option<Icon>,
    label: text::Fragment<'a>,
    message: Option<Message>,
    width: Length,
    height: f32,
    id: Option<Id>,
}

pub fn action<'a, Message>(
    kind: Kind,
    label: impl IntoFragment<'a>,
    message: Option<Message>,
) -> Action<'a, Message> {
    let (label, height) = (label.into_fragment(), size::CONTROL_HEIGHT);
    Action { kind, icon: None, label, message, width: Length::Shrink, height, id: None }
}

impl<Message> Action<'_, Message> {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn wide(mut self) -> Self {
        self.width = Fill;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }
}

impl<'a, Message: Clone + 'a> From<Action<'a, Message>> for Element<'a, Message> {
    fn from(action: Action<'a, Message>) -> Self {
        let kind = action.kind;
        let content = row![
            action.icon.map(|i| icon(i, size::ICON)),
            text(action.label).size(size::BODY).wrapping(text::Wrapping::None)
        ]
        .spacing(space::S)
        .align_y(Alignment::Center);
        let content = match action.width {
            Length::Shrink => container(content).center_y(Fill),
            _ => container(content).center(Fill),
        };
        let button = button(content)
            .width(action.width)
            .height(action.height)
            .padding([0.0, if action.icon.is_some() { space::M } else { space::L }])
            .style(move |_, status| button_style(kind, status))
            .on_press_maybe(action.message.clone());
        let mut focus = Focus::press(button, action.message);
        if let Some(id) = action.id {
            focus = focus.id(id);
        }
        focus.into()
    }
}

/// A square button that shows only an icon, so its tooltip is mandatory.
pub fn icon_button<'a, Message: Clone + 'a>(
    kind: Kind,
    symbol: Icon,
    help: &'a str,
    message: Option<Message>,
) -> Element<'a, Message> {
    tip_above(square(kind, symbol, message), help)
}

/// Like [`icon_button`], for buttons that open a menu.
pub fn icon_menu<'a, Message: Clone + 'a>(
    kind: Kind,
    symbol: Icon,
    help: &'a str,
    id: Id,
    message: Message,
) -> Element<'a, Message> {
    tip_above(square(kind, symbol, Some(message)).id(id), help)
}

fn square<'a, Message: Clone + 'a>(
    kind: Kind,
    symbol: Icon,
    message: Option<Message>,
) -> Focus<'a, Message> {
    let button = button(container(icon(symbol, size::ICON)).center(Fill))
        .width(32)
        .height(32)
        .padding(0)
        .style(move |_, status| button_style(kind, status))
        .on_press_maybe(message.clone());
    Focus::press(button, message)
}

pub fn tip_above<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    help: impl IntoFragment<'a>,
) -> Element<'a, Message> {
    let bubble = container(text(help).size(size::CAPTION))
        .padding([space::XS + 2.0, space::S])
        .max_width(260)
        .style(theme::tooltip);
    tooltip(content, bubble, tooltip::Position::Top)
        .gap(space::XS)
        .delay(Duration::from_millis(350))
        .into()
}

/// A tile that can be selected. `content` is styled by the caller.
pub fn tile<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    selected: bool,
    message: Message,
) -> button::Button<'a, Message> {
    button(content)
        .padding(0)
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (line, width) = match (selected, hovered) {
                (true, _) => (color::ACCENT, 2.0),
                (_, true) => (color::TEXT_MUTED, 1.0),
                _ => (color::OUTLINE, 1.0),
            };
            button::Style {
                background: Some(if hovered { color::CONTROL } else { color::CARD }.into()),
                text_color: if selected { color::TEXT } else { color::TEXT_SOFT },
                border: border::rounded(radius::M).width(width).color(line),
                shadow: Shadow::default(),
                snap: true,
            }
        })
        .on_press(message)
}

pub fn progress<'a, Message: 'a>(fraction: f32) -> Element<'a, Message> {
    level(fraction, color::ACCENT)
}

/// Like [`progress`], for amounts that are not moving towards a goal.
pub fn level<'a, Message: 'a>(fraction: f32, bar: Color) -> Element<'a, Message> {
    progress_bar(0.0..=1.0, fraction)
        .girth(BAR_HEIGHT)
        .style(move |_: &Theme| progress_bar::Style {
            background: color::OUTLINE.into(),
            bar: bar.into(),
            border: border::rounded(BAR_HEIGHT / 2.0),
        })
        .into()
}

pub fn dot<'a, Message: 'a>(color: Color) -> Element<'a, Message> {
    container(Space::new())
        .width(8)
        .height(8)
        .style(move |_| container::Style::default().background(color).border(border::rounded(4)))
        .into()
}

pub fn badge<'a, Message: 'a>(content: &'a str) -> Element<'a, Message> {
    container(text(content).size(size::CAPTION).color(color::TEXT_SOFT))
        .padding([2.0, space::S])
        .style(|_| {
            container::Style::default()
                .border(border::rounded(radius::S).width(1).color(color::OUTLINE))
        })
        .into()
}

pub fn scroll<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> scrollable::Scrollable<'a, Message> {
    scrollable(content)
        .direction(scrollable::Direction::Vertical(bar()))
        .style(theme::scrollbar)
        .width(Fill)
}

pub fn bar() -> scrollable::Scrollbar {
    scrollable::Scrollbar::new().width(6).scroller_width(6).margin(3)
}

/// A small toggle that unfolds something below it.
pub fn disclosure<'a, Message: Clone + 'a>(
    label: &'a str,
    open: bool,
    message: Message,
) -> Element<'a, Message> {
    let chevron = if open { Icon::ChevronDown } else { Icon::ChevronRight };
    let content = row![icon(chevron, size::ICON), text(label).size(size::LABEL)]
        .spacing(space::XS)
        .align_y(Alignment::Center);
    let toggle =
        button(content).padding([space::XS, 0.0]).on_press(message.clone()).style(|_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let text_color = if hovered { color::TEXT } else { color::TEXT_SOFT };
            button::Style { text_color, ..Default::default() }
        });
    Focus::press(toggle, Some(message)).into()
}

/// Technical text that can be scrolled and copied. It uses the normal font, because which
/// monospace font a system offers is unpredictable.
pub fn log<'a, Message: Clone + 'a>(
    content: impl IntoFragment<'a>,
    height: impl Into<Length>,
    copy: Message,
) -> Element<'a, Message> {
    let text = text(content).size(size::CAPTION).line_height(1.45).color(color::TEXT_SOFT);
    let padding = Padding::new(space::M).right(space::XXL);
    let lines = scroll(container(text).padding(padding).width(Fill)).anchor_bottom().height(height);
    let copy = container(icon_button(Kind::Secondary, Icon::Copy, "Copy text", Some(copy)))
        .align_right(Fill)
        .padding([space::S, space::L]);
    container(iced::widget::stack![lines, copy]).max_height(LOG_LIMIT).style(theme::well).into()
}

/// A centred message for empty, loading and error states.
pub fn message<'a, Message: 'a>(
    symbol: Element<'a, Message>,
    heading: &'a str,
    explanation: impl IntoFragment<'a>,
) -> iced::widget::Column<'a, Message> {
    column![
        symbol,
        subtitle(heading).align_x(Alignment::Center),
        soft(explanation).align_x(Alignment::Center),
    ]
    .spacing(space::S)
    .align_x(Alignment::Center)
    .max_width(420)
}

/// Exclusive choices next to each other. Fills the available width if `wide`.
pub fn segmented<'a, Message: Clone + 'a>(
    choices: impl IntoIterator<Item = (Option<Icon>, &'a str, bool, Message)>,
    wide: bool,
) -> Element<'a, Message> {
    let choices = choices.into_iter().map(|(symbol, name, selected, message)| {
        let content = row![
            symbol.map(|symbol| icon(symbol, size::ICON)),
            (!name.is_empty()).then(|| text(name).size(size::LABEL).wrapping(text::Wrapping::None))
        ]
        .spacing(space::S)
        .align_y(Alignment::Center);
        let content = container(content).padding([0.0, space::M]);
        let content = if wide { content.center(Fill) } else { content.center_y(Fill) };
        let button = button(content)
            .width(if wide { Fill } else { Length::Shrink })
            .height(28)
            .padding(0)
            .on_press(message.clone())
            .style(move |_, status| {
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: selected.then(|| color::CONTROL.into()),
                    text_color: if selected || hovered { color::TEXT } else { color::TEXT_SOFT },
                    border: border::rounded(radius::M - 2.0),
                    ..Default::default()
                }
            });
        Focus::press(button, Some(message)).radius(radius::M - 2.0).into()
    });
    let row = row(choices).spacing(2).width(if wide { Fill } else { Length::Shrink });
    container(row).padding(3).style(theme::well).into()
}

/// A button that shows the current choice and opens a list of others.
pub fn select<'a, Message: Clone + 'a>(
    id: Id,
    content: impl Into<Element<'a, Message>>,
    height: f32,
    open: bool,
    message: Message,
) -> Element<'a, Message> {
    let chevron = icon(Icon::ChevronsUpDown, size::ICON).color(color::TEXT_MUTED);
    let content =
        row![container(content).width(Fill), chevron].spacing(space::S).align_y(Alignment::Center);
    let button = button(container(content).center_y(Fill))
        .width(Fill)
        .height(height)
        .padding([0.0, space::M])
        .on_press(message.clone())
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let line = match (open, hovered) {
                (true, _) => color::ACCENT,
                (_, true) => color::TEXT_DISABLED,
                _ => color::OUTLINE,
            };
            button::Style {
                background: Some(if hovered { color::CONTROL } else { color::CARD }.into()),
                text_color: color::TEXT,
                border: border::rounded(radius::M).width(1).color(line),
                shadow: Shadow::default(),
                snap: true,
            }
        });
    Focus::press(button, Some(message)).id(id).into()
}

/// One line of a menu.
pub fn entry<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    id: Option<Id>,
    message: Option<Message>,
) -> Element<'a, Message> {
    let button = button(content)
        .width(Fill)
        .padding([space::S, space::M])
        .on_press_maybe(message.clone())
        .style(|_, status| button::Style {
            background: match status {
                button::Status::Hovered | button::Status::Pressed => Some(color::CONTROL.into()),
                _ => None,
            },
            text_color: match status {
                button::Status::Disabled => color::TEXT_DISABLED,
                _ => color::TEXT,
            },
            border: border::rounded(radius::M),
            ..Default::default()
        });
    let focus = Focus::press(button, message);
    if let Some(id) = id { focus.id(id).into() } else { focus.into() }
}

/// A word that does something when it is clicked.
pub fn chip<'a, Message: Clone + 'a>(
    label: impl IntoFragment<'a>,
    message: Option<Message>,
) -> Element<'a, Message> {
    let button = button(text(label).size(size::CAPTION).wrapping(text::Wrapping::None))
        .padding([3.0, space::S])
        .on_press_maybe(message.clone())
        .style(|_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(
                    if hovered { color::CONTROL_HOVER } else { color::CONTROL }.into(),
                ),
                text_color: if hovered { color::TEXT } else { color::TEXT_SOFT },
                border: border::rounded(radius::S),
                ..Default::default()
            }
        });
    Focus::press(button, message).radius(radius::S).into()
}

pub fn field<'a, Message: Clone + 'a>(
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
) -> text_input::TextInput<'a, Message> {
    text_input(placeholder, value)
        .on_input(on_input)
        .size(size::BODY)
        .padding([7.0, space::M])
        .style(theme::input)
}

/// A slider that also reacts to the arrow keys. `set` gets values within `range`.
pub fn slide<'a, Message: Clone + 'a>(
    range: std::ops::RangeInclusive<i32>,
    value: i32,
    step: i32,
    set: impl Fn(i32) -> Message + Clone + 'a,
) -> Focus<'a, Message> {
    let (low, high) = (*range.start(), *range.end());
    let change = set.clone();
    let slider = slider(range, value, change).step(step).style(theme::slider_style);
    let keys = move |key| match key {
        Named::ArrowLeft => Some(set((value - step).max(low))),
        Named::ArrowRight => Some(set((value + step).min(high))),
        _ => None,
    };
    Focus::new(slider, Some(keys))
}

/// A picture that fills its place, or a quiet symbol until there is one.
pub fn cover<'a, Message: 'a>(picture: Option<&Picture>, symbol: Icon) -> Element<'a, Message> {
    match picture {
        Some(picture) => cover::Cover::new(picture).into(),
        None => container(icon(symbol, 20.0).color(color::TEXT_DISABLED))
            .center(Fill)
            .style(|_| {
                container::Style::default()
                    .background(color::PANEL)
                    .border(border::rounded(radius::S))
            })
            .into(),
    }
}

/// A short explanation with a symbol in front of it.
pub fn note<'a, Message: 'a>(
    symbol: Icon,
    color: Color,
    content: impl IntoFragment<'a>,
) -> Element<'a, Message> {
    let symbol = container(icon(symbol, 14.0).color(color)).padding([1.0, 0.0]);
    row![symbol, caption(content).color(color::TEXT_SOFT).width(Fill)].spacing(space::S).into()
}
