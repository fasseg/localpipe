//! Everything in `Settings`, each with an explanation.

use iced::keyboard::key::Named;
use iced::widget::{column, container, row, slider, toggler};
use iced::{Alignment, Element, Fill};
use lp_core::Settings;
use lucide_icons::Icon;

use super::{line, page};
use crate::state::{Message, State};
use crate::theme::{self, color, size, space};
use crate::widgets::focus::Focus;
use crate::widgets::{Kind, action, badge, body, icon, icon_button, soft, subtitle};

mod hosts;

/// Connects Claude Code in every project. Agents may then use the files of the project they are in.
pub const CONNECT: &str = "claude mcp add --scope user localpipe -- localpipe mcp";
const RESERVE_STEP: f32 = 0.5;
const MAX_RESERVE: f32 = 8.0;
/// Minutes the slider offers. 0 means never and sits at the far end.
const UNLOAD_AFTER: [u32; 9] = [1, 2, 5, 10, 15, 30, 60, 120, 0];

pub fn view(state: &State) -> Element<'_, Message> {
    let settings = &state.settings;

    let engine = card(
        "Engine",
        None,
        vec![
            row_of(
                "Start with localpipe",
                "The engine is ready sooner, but the app uses the graphics card from the start.",
                false,
                switch(settings.start_engine_on_launch, |on| Settings {
                    start_engine_on_launch: on,
                    ..settings.clone()
                }),
            ),
            row_of(
                "Live preview",
                "Shows the image while it is being made. Turning this off saves a little time.",
                true,
                switch(settings.live_preview, |on| Settings {
                    live_preview: on,
                    ..settings.clone()
                }),
            ),
        ],
    );
    let memory = card(
        "Graphics memory",
        None,
        vec![
            row_of(
                "Keep free for other programs",
                "The desktop and games need some memory too. If images fail for lack of memory, \
                 a lower value helps. If the desktop stutters, a higher one does.",
                true,
                reserve(settings),
            ),
            row_of(
                "Unload models when idle",
                "Gives the memory back to games. The next image then takes a few seconds longer \
                 to start.",
                false,
                unload(settings),
            ),
        ],
    );

    let copy = icon_button(
        Kind::Secondary,
        Icon::Copy,
        "Copy the command",
        Some(Message::Copy(CONNECT.into())),
    );
    let agents = card(
        "Agents",
        Some(
            "Coding agents such as Claude Code can make pictures, 3D models and materials for \
             your project. Their jobs appear in the queue and in the library.",
        ),
        vec![
            row_of(
                "Let agents use localpipe",
                "They cannot delete results, change settings or see your keys.",
                false,
                switch(settings.agents, |on| Settings { agents: on, ..settings.clone() }),
            ),
            column![
                body("Connect Claude Code"),
                soft("Run this once in a terminal, then start Claude Code in your project."),
                row![
                    container(body(CONNECT).size(size::LABEL))
                        .padding([space::S, space::M])
                        .width(Fill)
                        .style(theme::fill(color::CONTROL)),
                    copy,
                ]
                .spacing(space::S)
                .align_y(Alignment::Center),
            ]
            .spacing(space::S)
            .into(),
        ],
    );

    let restart = state.needs_restart().then(|| restart_hint(state));
    let content = column![restart, hosts::view(state), engine, memory, agents].spacing(space::L);
    page("Settings", "Changes are saved right away.", content)
}

fn restart_hint(state: &State) -> Element<'_, Message> {
    let note = if state.jobs.on_engine().is_some() {
        "What the engine is making now would be interrupted."
    } else {
        "This takes a few seconds."
    };
    let text = column![body("Restart the engine to apply your changes"), soft(note)];
    let content = row![
        icon(Icon::RotateCw, 18.0).color(color::ACCENT),
        text.spacing(space::XS).width(Fill),
        action(Kind::Primary, "Restart engine", Some(Message::RestartEngine)),
    ]
    .spacing(space::L)
    .align_y(Alignment::Center);
    container(content).padding(space::L).width(Fill).style(theme::hint).into()
}

fn card<'a>(
    name: &'a str,
    about: Option<&'a str>,
    rows: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let header = column![subtitle(name), about.map(soft)].spacing(space::XS);
    let mut content = column![header].spacing(space::L);
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            content = content.push(line());
        }
        content = content.push(row);
    }
    container(content).padding(space::L).width(Fill).style(theme::card).into()
}

fn row_of<'a>(
    name: &'a str,
    explanation: &'a str,
    after_restart: bool,
    control: Element<'a, Message>,
) -> Element<'a, Message> {
    let badge = after_restart.then(|| badge("After engine restart"));
    let heading = row![body(name), badge].spacing(space::M).align_y(Alignment::Center);
    let text = column![heading, soft(explanation)].spacing(space::XS).width(Fill);
    row![text, container(control).align_right(232)]
        .spacing(space::XL)
        .align_y(Alignment::Center)
        .into()
}

fn switch<'a>(on: bool, change: impl Fn(bool) -> Settings) -> Element<'a, Message> {
    let toggled = Message::SaveSettings(change(!on));
    let press = toggled.clone();
    let toggler =
        toggler(on).on_toggle(move |_| press.clone()).size(22).style(theme::toggler_style);
    Focus::press(toggler, Some(toggled)).radius(11.0).into()
}

/// A slider that saves when it is released, with its value on the right.
fn value_slider<'a>(
    range: std::ops::RangeInclusive<i32>,
    value: i32,
    shown: String,
    change: impl Fn(i32) -> Settings + 'a + Clone,
) -> Element<'a, Message> {
    let (low, high) = (*range.start(), *range.end());
    let edit = change.clone();
    let slider = slider(range, value, move |value| Message::EditSettings(edit(value)))
        .on_release(Message::CommitSettings)
        .style(theme::slider_style);
    let keys = move |key| {
        let value = match key {
            Named::ArrowLeft => value - 1,
            Named::ArrowRight => value + 1,
            _ => return None,
        };
        Some(Message::SaveSettings(change(value.clamp(low, high))))
    };
    row![Focus::new(slider, Some(keys)), container(body(shown).size(size::LABEL)).align_right(60)]
        .spacing(space::M)
        .align_y(Alignment::Center)
        .into()
}

fn reserve(settings: &Settings) -> Element<'_, Message> {
    let value = (settings.reserve_vram_gb / RESERVE_STEP).round() as i32;
    let shown = format!("{:.1} GB", settings.reserve_vram_gb);
    value_slider(0..=(MAX_RESERVE / RESERVE_STEP) as i32, value, shown, |value| Settings {
        reserve_vram_gb: value as f32 * RESERVE_STEP,
        ..settings.clone()
    })
}

fn unload(settings: &Settings) -> Element<'_, Message> {
    let minutes = settings.unload_after_minutes;
    let last = UNLOAD_AFTER.len() - 1;
    let index = match minutes {
        0 => last,
        _ => UNLOAD_AFTER[..last].iter().position(|m| *m >= minutes).unwrap_or(last - 1),
    };
    let shown = match minutes {
        0 => "Never".into(),
        60.. if minutes.is_multiple_of(60) => format!("{} h", minutes / 60),
        _ => format!("{minutes} min"),
    };
    value_slider(0..=last as i32, index as i32, shown, |index| Settings {
        unload_after_minutes: UNLOAD_AFTER[index as usize],
        ..settings.clone()
    })
}
