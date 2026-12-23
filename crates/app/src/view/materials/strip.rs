//! The latest materials, or the latest sets of pieces. A click puts one on the page.

use iced::Element;
use lp_core::Job;

use super::edit;
use crate::state::materials::item::Item;
use crate::state::materials::{Message as Edit, Tab};
use crate::state::{Message, RECENT_RESULTS, State};
use crate::view::steps;

pub fn view(state: &State, height: f32) -> Option<Element<'_, Message>> {
    let jobs: Vec<&Job> = match state.materials.tab {
        Tab::Material => state.material_ends(),
        Tab::Pieces => state.kits().collect(),
    };
    let shown = state.material_on_page().map(|job| job.id);
    let tile = |job| {
        let tag = Item::of(job).map(|item| item.tag());
        steps::result(state, job, tag, shown == Some(job.id), edit(Edit::Open(job.id)))
    };
    steps::strip(jobs.into_iter().take(RECENT_RESULTS).map(tile).collect(), height)
}
