//! The latest 3D models of all objects. A click puts one on the page.

use iced::Element;

use super::{Edit, edit};
use crate::state::studio::asset::Asset;
use crate::state::{Message, RECENT_RESULTS, State};
use crate::view::steps;

pub fn view(state: &State, height: f32) -> Option<Element<'_, Message>> {
    let tile = |job| {
        let tag = Asset::of(job).map(|asset| asset.tag());
        let selected = state.studio.shown == Some(job.id);
        steps::result(state, job, tag, selected, edit(Edit::Open(job.id)))
    };
    steps::strip(state.studio_models().take(RECENT_RESULTS).map(tile).collect(), height)
}
