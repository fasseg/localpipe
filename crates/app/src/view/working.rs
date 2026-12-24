//! What is known about a running job.

use iced::widget::{column, row};
use iced::{Alignment, Element, Fill};
use lp_core::api::{Command, Progress};
use lp_core::training::{DESCRIBE, TRAIN};
use lp_core::{ErrorKind, Job};
use lucide_icons::Icon;

use crate::format;
use crate::state::materials::{self, Detail};
use crate::state::studio::shape::Quality;
use crate::state::studio::{self, asset::Asset};
use crate::state::{Message, State};
use crate::theme::space;
use crate::widgets::{Kind, action, body, busy_bar, caption, gap, progress, soft};

pub fn bar<'a>(now: Option<&Progress>) -> Element<'a, Message> {
    match now.and_then(|now| now.step) {
        Some((step, of)) => progress(step as f32 / of.max(1) as f32),
        None => busy_bar(),
    }
}

/// The current stage with its progress and the way to stop it.
pub fn view<'a>(state: &'a State, job: &'a Job, cancel: Message) -> Element<'a, Message> {
    let now = state.progress_of(job);
    let steps = now.and_then(|now| now.step);
    let status = row![
        body(now.map_or("Preparing", |now| &now.stage)),
        steps.map(|(step, of)| soft(format!("Step {step} of {of}"))),
        gap(),
        state.elapsed(job).map(|time| caption(format::duration(time))),
    ]
    .spacing(space::M)
    .align_y(Alignment::Center);
    row![
        column![status, bar(now)].spacing(space::S).width(Fill),
        action(Kind::Secondary, "Cancel", Some(cancel)).icon(Icon::X)
    ]
    .spacing(space::M)
    .align_y(Alignment::Center)
    .into()
}

/// The way out if the graphics memory was not enough: what the button says and does.
pub fn needs_less_memory(job: &Job) -> Option<(&'static str, Message)> {
    // A training and its descriptions have only one way to work.
    let has_no_other = matches!(job.spec.workflow.as_str(), TRAIN | DESCRIBE);
    if job.error.as_ref()?.kind != ErrorKind::OutOfMemory || has_no_other {
        return None;
    }
    let less = || Message::Send(Command::Retry { job: job.id, low_memory: true });
    if job.spec.workflow == Detail::Double.workflow() {
        let smaller = Message::Materials(materials::Message::SmallerMaps(job.id));
        return Some(("Make it in 1K instead", smaller));
    }
    match Asset::of(job) {
        None => Some(("Retry with less memory", less())),
        // The engine cannot save memory in most steps to a 3D model, but a draft needs less.
        Some(asset) => {
            let smaller = asset.quality().is_some_and(|quality| quality != Quality::Draft);
            let draft = Message::Studio(studio::Message::DraftInstead(job.id));
            smaller.then_some(("Make a draft instead", draft))
        }
    }
}
