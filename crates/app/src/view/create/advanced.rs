//! Settings that only matter to people who know what they do.

use iced::widget::{column, row};
use iced::{Element, Fill};

use super::section;
use crate::state::create::{
    CFG, FLUX_STEPS, Message as Edit, SAMPLERS, SCHEDULERS, SDXL_STEPS, STEPS,
};
use crate::state::workflow::Engine;
use crate::state::{Menu, Message, State};
use crate::theme::space;
use crate::view::dropdown;
use crate::widgets::{caption, field, label, slide};

/// Qwen-Image works with a fixed schedule, so there is nothing to set.
pub fn exists(state: &State) -> bool {
    state.create.base().engine() != Engine::Qwen
}

pub fn view(state: &State) -> Element<'_, Message> {
    let form = &state.create;
    match form.base().engine() {
        Engine::ZImage => steps(
            (STEPS, form.steps),
            Edit::Steps,
            "8 is right for this model. More rarely look better.",
        ),
        Engine::Flux => steps(
            (FLUX_STEPS, form.flux_steps),
            Edit::FluxSteps,
            "16 is a good value. More steps add detail and take longer.",
        ),
        Engine::Qwen => column![].into(),
        Engine::Sdxl => sdxl(state),
    }
}

fn steps<'a>(
    (range, value): (std::ops::RangeInclusive<u32>, u32),
    set: fn(u32) -> Edit,
    about: &'a str,
) -> Element<'a, Message> {
    let range = *range.start() as i32..=*range.end() as i32;
    let slider =
        slide(range, value as i32, 1, move |steps| Message::Create(set(steps.unsigned_abs())));
    let content = column![slider, caption(about)].spacing(space::XS);
    section("Steps", Some(value.to_string()), content)
}

fn sdxl(state: &State) -> Element<'_, Message> {
    let sdxl = &state.create.sdxl;
    let tenths = |value: f64| (value * 10.0).round() as i32;
    let cfg = slide(tenths(*CFG.start())..=tenths(*CFG.end()), tenths(sdxl.cfg), 5, |value| {
        Message::Create(Edit::Cfg(f64::from(value) / 10.0))
    });
    let cfg = column![cfg, caption("How strictly the image follows the prompt.")];
    // Jobs from elsewhere can use names that this list does not have.
    let choice = |which, all: &'static [(&str, &str)], value: &str, set: fn(String) -> Edit| {
        let name = all.iter().find(|(id, _)| *id == value).map_or(value, |(_, name)| name);
        let value = value.to_owned();
        dropdown(state, which, name.to_owned(), 220.0, move || {
            let choice = |(id, name): &(&str, &str)| {
                let message = Message::Create(set((*id).to_owned()));
                ((*name).to_owned(), *id == value, message)
            };
            all.iter().map(choice).collect()
        })
    };
    let sampler = choice(Menu::Sampler, &SAMPLERS, &sdxl.sampler, Edit::Sampler);
    let scheduler = choice(Menu::Scheduler, &SCHEDULERS, &sdxl.scheduler, Edit::Scheduler);
    let negative = field("Things you do not want to see", &sdxl.negative, |text| {
        Message::Create(Edit::Negative(text))
    });
    let named = |name, control| column![label(name), control].spacing(space::XS + 2.0).width(Fill);
    column![
        section("Avoid", None, negative),
        steps((SDXL_STEPS, sdxl.steps), Edit::SdxlSteps, "Between 25 and 35 is usual."),
        section("Prompt strength (CFG)", Some(format!("{:.1}", sdxl.cfg)), cfg.spacing(space::XS)),
        row![named("Sampler", sampler), named("Scheduler", scheduler)].spacing(space::S),
    ]
    .spacing(space::L)
    .into()
}
