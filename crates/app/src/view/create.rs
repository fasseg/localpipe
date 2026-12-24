//! Prompt and options on the left, the image in the centre, recent results below it.
//!
//! The form stays short: options for the starting picture only appear once there is one, and
//! what depends on the model only for the models that have it.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{Space, column, container, responsive, row, text_editor};
use iced::{Alignment, Element, Fill, Length, Theme, border};
use lp_core::api::EngineState;
use lucide_icons::Icon;

use super::{MENU_START, button_id, choose, download, line, menu, upright_line};
use crate::state::create::{Blocked, Create, Known, MAX_IMAGES, Message as Edit, SHAPES};
use crate::state::workflow::Use;
use crate::state::{Menu, Message, State};
use crate::theme::{self, color, size, space};
use crate::widgets::focus::Focus;
use crate::widgets::{
    Kind, action, body, caption, disclosure, elide, entry, field, gap, icon, icon_button, label,
    scroll, tile, tip_above,
};

mod advanced;
pub mod canvas;
mod loras;
pub mod model;
mod source;

/// Windows below this height get a denser form, so that nothing has to be scrolled.
pub const COMPACT_BELOW: f32 = 760.0;

/// Sizes that depend on the height of the window.
#[derive(Clone, Copy)]
pub struct Fit {
    pub compact: bool,
}

impl Fit {
    pub fn pick(self, normal: f32, compact: f32) -> f32 {
        if self.compact { compact } else { normal }
    }

    /// Shared by the Generate button and the results next to it, so that their edges line up.
    pub fn bottom(self) -> f32 {
        self.pick(104.0, 88.0)
    }
}

pub fn view(state: &State) -> Element<'_, Message> {
    responsive(|area| {
        let form_width = if area.width < 1000.0 { 328.0 } else { 348.0 };
        let fit = Fit { compact: area.height < COMPACT_BELOW };
        row![
            container(form(state, fit)).width(form_width).height(Fill),
            upright_line(),
            column![canvas::view(state), canvas::strip(state, fit.bottom())]
        ]
        .into()
    })
    .into()
}

fn form(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.create;
    let has_advanced = advanced::exists(state);
    let fields = column![
        model::view(state, form, Menu::Model, Message::Create, fit.compact),
        prompt(state, fit),
        source::view(state),
        sizes(state, fit),
        images(form.images),
        seed(state, fit),
        loras::view(state),
        has_advanced.then(|| {
            disclosure("Advanced", form.advanced, Message::Create(Edit::ToggleAdvanced))
        }),
        (has_advanced && form.advanced).then(|| advanced::view(state)),
    ]
    .spacing(fit.pick(space::L + space::XS, 10.0));
    let fields = container(fields).padding([fit.pick(space::L, space::M), space::L]);
    column![scroll(fields).height(Fill), extras(state), line(), footer(state, fit)].into()
}

pub fn section<'a>(
    name: &'a str,
    value: Option<String>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let header = row![label(name), gap(), value.map(caption)].align_y(Alignment::Center);
    column![header, content.into()].spacing(space::S).into()
}

fn prompt(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.create;
    let placeholder = if state.create.sources.is_empty() {
        "Describe the image: subject, surroundings, light, style"
    } else {
        match form.purpose {
            Use::Edit => "Say what to change, for example: make it winter, keep the house",
            Use::Repaint => "Describe what belongs in the painted area",
            _ => "Describe the image you want in the end",
        }
    };
    let editor = text_editor(&form.prompt)
        .placeholder(placeholder)
        .on_action(|action| Message::Create(Edit::Prompt(action)))
        .key_binding(|press| {
            let enter = press.key == Key::Named(Named::Enter);
            if enter && press.modifiers == Modifiers::CTRL {
                Some(text_editor::Binding::Custom(Message::Generate))
            } else {
                text_editor::Binding::from_key_press(press)
            }
        })
        .size(size::BODY)
        .line_height(1.45)
        .padding(fit.pick(space::M, 10.0))
        .height(if form.sources.is_empty() { fit.pick(136.0, 100.0) } else { 100.0 })
        .style(theme::editor);
    let presets = (!state.presets.is_empty()).then(|| presets(state));
    let header = row![label("Prompt"), gap(), presets].align_y(Alignment::Center);
    let full = form.preset.is_some().then(|| full_text(state, form, Message::Create));
    column![header, editor, full].spacing(space::XS + 2.0).into()
}

fn presets(state: &State) -> Element<'_, Message> {
    let form = &state.create;
    let chosen = form.preset.as_deref().and_then(|id| state.known().preset(id));
    let name = chosen.map_or("Preset", |preset| &preset.name);
    let kind = if chosen.is_some() { Kind::On } else { Kind::Secondary };
    let button = action(kind, name, Some(Message::OpenMenu(Menu::Preset)))
        .icon(Icon::Sparkles)
        .height(28.0)
        .id(button_id(Menu::Preset));
    menu(state, Menu::Preset, button, 320.0, || {
        let line = |name, about, selected: bool, id: Option<String>, first: bool| {
            let mark = selected.then(|| icon(Icon::Check, size::ICON).color(color::ACCENT));
            let text = column![body(name), caption(about)].spacing(2).width(Fill);
            let content = row![text, mark].spacing(space::S).align_y(Alignment::Center);
            let message = choose(Message::Create(Edit::Preset(id)));
            entry(content, first.then_some(MENU_START), Some(message))
        };
        let none = line("No preset", "Only what you write", chosen.is_none(), None, true);
        let presets = state.presets.iter().map(|preset| {
            let selected = form.preset.as_ref() == Some(&preset.id);
            line(&preset.name, &preset.description, selected, Some(preset.id.clone()), false)
        });
        column![none].extend(presets).into()
    })
}

/// What the preset turns the prompt into.
pub fn full_text<'a>(
    state: &'a State,
    form: &'a Create,
    message: fn(Edit) -> Message,
) -> Element<'a, Message> {
    let toggle = message(Edit::ToggleFullText);
    let known: Known<'_> = state.known();
    let text = form.full_text.then(|| {
        let written = if form.prompt_text().is_empty() { "…" } else { &form.prompt_text() };
        let preset = form.preset.as_deref().and_then(|id| known.preset(id));
        let text = preset.map_or(String::new(), |preset| preset.apply(written));
        container(caption(text).color(color::TEXT_SOFT).line_height(1.45))
            .padding([space::S, space::M])
            .width(Fill)
            .style(theme::well)
    });
    let label = if form.full_text { "Hide full text" } else { "Show full text" };
    column![disclosure(label, form.full_text, toggle), text].spacing(space::XS).into()
}

fn sizes(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.create;
    let (width, height) = form.output_size();
    let follows = !form.sources.is_empty() && form.size_of_picture;
    let height_of_tile = fit.pick(58.0, 48.0);
    let shape = |(width, height): (u32, u32), selected: bool| {
        let (width, height) = (width as f32, height as f32);
        let scale = fit.pick(20.0, 16.0) / width.max(height);
        let outline = if selected { color::ACCENT } else { color::TEXT_MUTED };
        let shape = container(Space::new()).width(width * scale).height(height * scale).style(
            move |_: &Theme| {
                container::Style::default().border(border::rounded(2).width(1.5).color(outline))
            },
        );
        container(shape).center_y(fit.pick(22.0, 18.0))
    };
    let option = |symbol: Element<'static, Message>,
                  name: &'static str,
                  help,
                  selected,
                  message: Message| {
        let text = if selected { color::TEXT } else { color::TEXT_SOFT };
        let content = column![symbol, caption(name).color(text)]
            .spacing(fit.pick(space::XS, 2.0))
            .align_x(Alignment::Center);
        let tile = tile(container(content).center(Fill), selected, message.clone())
            // Five of them only fit if each takes the room that its name needs.
            .width(if form.sources.is_empty() {
                Fill
            } else {
                Length::FillPortion(3 + name.len() as u16)
            })
            .height(height_of_tile);
        tip_above(Focus::press(tile, Some(message)), help)
    };
    let picture = (!form.sources.is_empty()).then(|| {
        let outline = if follows { color::ACCENT } else { color::TEXT_MUTED };
        let symbol = container(icon(Icon::Image, size::ICON).color(outline));
        let symbol = symbol.center_y(fit.pick(22.0, 18.0)).into();
        let help = "The same shape as the starting picture";
        option(symbol, "Same", help, follows, Message::Create(Edit::SizeOfPicture))
    });
    let shapes = SHAPES.iter().map(|preset| {
        // A preset's size may differ by a few pixels and is still the same shape.
        let ratio = |(width, height): (u32, u32)| width as f32 / height as f32;
        let selected = !follows && (ratio(form.size) / ratio(preset.size) - 1.0).abs() < 0.03;
        let message = Message::Create(Edit::Size(preset.size.0, preset.size.1));
        option(shape(preset.size, selected).into(), preset.name, preset.ratio, selected, message)
    });
    let tiles = row![picture].extend(shapes).spacing(space::XS + 2.0);
    section("Size", Some(format!("{width} × {height}")), tiles)
}

fn images<'a>(count: u32) -> Element<'a, Message> {
    let set = |count| Message::Create(Edit::Images(count));
    let less = (count > 1).then(|| set(count - 1));
    let more = (count < MAX_IMAGES).then(|| set(count + 1));
    row![
        label("Number of images"),
        gap(),
        icon_button(Kind::Secondary, Icon::Minus, "One less", less),
        container(body(count.to_string())).center_x(40),
        icon_button(Kind::Secondary, Icon::Plus, "One more", more),
    ]
    .align_y(Alignment::Center)
    .into()
}

fn seed(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.create;
    let (kind, symbol, help) = if form.seed_locked {
        (Kind::On, Icon::LockKeyhole, "Unlock: use a new seed for every run")
    } else {
        (Kind::Secondary, Icon::LockKeyholeOpen, "Lock: keep this seed for the next run")
    };
    let number = field("Number", &form.seed, |text| Message::Create(Edit::Seed(text)));
    let roll = Some(Message::Create(Edit::RollSeed));
    let lock = Some(Message::Create(Edit::ToggleSeedLock));
    let controls = row![
        label("Seed"),
        number.padding([6.0, space::M]),
        icon_button(Kind::Secondary, Icon::Dices, "Roll a new seed", roll),
        icon_button(kind, symbol, help, lock),
    ]
    .spacing(space::S)
    .align_y(Alignment::Center);

    let note = match (form.seed.parse::<i64>(), form.images, form.seed_locked) {
        (Ok(first), 2.., _) => format!("Uses {first} to {}", first + i64::from(form.images) - 1),
        (_, _, true) => "Same seed and settings, same image".into(),
        _ => "Changes after every run".into(),
    };
    let note = (!fit.compact).then(|| caption(note));
    column![controls, note].spacing(space::XS + 2.0).into()
}

/// Everything besides the prompt that the next image is made with, if there is anything.
fn extras(state: &State) -> Option<Element<'_, Message>> {
    let extras = state.create.extras(state.known());
    if extras.is_empty() {
        return None;
    }
    let text = format!("Also used: {}", extras.join(", "));
    let clear = action(Kind::Ghost, "Clear", Some(Message::Create(Edit::OnlyPrompt))).height(28.0);
    let content = row![
        container(elide(text, size::CAPTION, color::TEXT_SOFT)).width(Fill),
        tip_above(clear, "Use only the prompt for the next image"),
    ];
    let content = content.spacing(space::S).align_y(Alignment::Center);
    let content = container(content).padding([space::XS, space::L]);
    Some(column![line(), content].into())
}

/// The Generate button and, if it is disabled, the reason.
fn footer(state: &State, fit: Fit) -> Element<'_, Message> {
    let form = &state.create;
    let blocked = state.specs().err();
    let label = match form.images {
        1 => "Generate".to_owned(),
        count => format!("Generate {count} images"),
    };
    let ready = (blocked.is_none() && !form.saving_mask).then_some(Message::Generate);
    let generate = action(Kind::Primary, label, ready).icon(Icon::WandSparkles).wide();
    let generate = generate.height(fit.pick(44.0, 40.0));
    let idle = matches!(state.engine, EngineState::Stopped | EngineState::Failed { .. });
    let hint = match blocked {
        Some(Blocked::ModelMissing(_)) => {
            let needed = state.needed_models(&form.base(), form.workflow());
            let content = column![download::needed(state, &needed), generate].spacing(space::M);
            return container(content).padding([space::M, space::L]).into();
        }
        Some(Blocked::EmptyPrompt) => "Write a prompt to start",
        Some(Blocked::InvalidSeed) => "Enter a seed or roll a new one",
        Some(Blocked::CheckpointMissing) => "This checkpoint is not installed any more",
        Some(Blocked::PictureMissing) => "A picture is missing. Remove or replace it",
        Some(Blocked::PictureLoading) => "Preparing the picture",
        Some(Blocked::EmptyMask) => "Paint over the area that should change",
        None if idle => "Ctrl + Enter. Also starts the engine.",
        None => "Ctrl + Enter",
    };
    let content = column![generate, container(caption(hint)).center_x(Fill)]
        .spacing(fit.pick(space::S, space::XS + 2.0));
    container(content).padding([0.0, space::L]).center_y(fit.bottom()).into()
}
