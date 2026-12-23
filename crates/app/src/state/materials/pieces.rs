//! How the part of the Materials page for building pieces changes.

use std::path::Path;

use lp_core::material::PIECES;
use lp_core::{Job, JobId, JobStatus};

use super::item::{Item, Kind};
use super::kit::{Kit, Part, Step};
use super::{Tab, Waiting};
use crate::state::studio::ModelNext;
use crate::state::{Effect, State};

impl State {
    fn show_kit_step(&mut self, step: Step, effects: &mut Vec<Effect>) {
        (self.materials.tab, self.materials.kit_step) = (Tab::Pieces, step);
        self.scroll_to_step(effects);
    }

    pub(super) fn cover_with(&mut self, part: Part, material: Option<JobId>) {
        let title = material.and_then(|id| self.jobs.get(id)).map(|job| job.spec.title.clone());
        let page = &mut self.materials;
        match part {
            Part::Walls => {
                page.kit.walls = material;
                if page.kit.name.trim().is_empty()
                    && let Some(title) = title
                {
                    page.kit.update(super::kit::Message::Name(title));
                }
            }
            Part::Floors => page.kit.floors = material,
        }
    }

    pub(super) fn kit_forward(&mut self, effects: &mut Vec<Effect>) {
        match self.materials.kit_step {
            Step::Cover => self.show_kit_step(Step::Pieces, effects),
            Step::Pieces => match self.kit_next() {
                ModelNext::Continue => self.show_kit_step(Step::Export, effects),
                ModelNext::Show(id) => self.open_in_materials(id, effects),
                ModelNext::Make => {
                    let Some(params) = self.kit_params() else { return };
                    let page = &mut self.materials;
                    page.kit_waiting =
                        Waiting { starting: Some(Step::Pieces), ..Waiting::default() };
                    let name = page.kit.name.trim();
                    let title = if name.is_empty() { "Building pieces" } else { name }.to_owned();
                    let mut spec = self.material_spec(PIECES, &title, params);
                    // They have nothing to do with the material on the other side of the page.
                    (spec.written_prompt, spec.preset) = (None, None);
                    self.queue(vec![spec], effects);
                }
            },
            Step::Export => {}
        }
    }

    pub(super) fn open_kit(&mut self, job: &Job, effects: &mut Vec<Effect>) {
        let maker = |part: Part| {
            let maker = self.jobs.maker(Path::new(part.material(job)?))?;
            Some(maker.id)
        };
        let (walls, floors) = (maker(Part::Walls), maker(Part::Floors));
        let page = &mut self.materials;
        if page.built != Some(job.id) {
            page.clear_kit();
        }
        page.kit = Kit { walls, floors, ..Kit::from_job(job) };
        page.kit_waiting = Waiting::default();
        page.built = (job.status == JobStatus::Succeeded).then_some(job.id);
        self.show_kit_step(Step::Pieces, effects);
    }

    pub(super) fn kit_job_changed(&mut self, job: &Job, added: bool, finished: bool) {
        let page = &mut self.materials;
        if added {
            page.kit_waiting.starting = None;
        }
        if finished && page.kit_waiting.follow {
            page.built = Some(job.id);
        }
    }

    pub(super) fn kit_forget(&mut self, id: JobId) {
        let page = &mut self.materials;
        if page.kit.walls == Some(id) {
            page.kit.walls = None;
        }
        if page.kit.floors == Some(id) {
            page.kit.floors = None;
        }
        if page.built == Some(id) {
            page.built = None;
        }
        while !self.kit_reached(self.materials.kit_step) {
            let before = Step::ALL.iter().rev().find(|step| **step < self.materials.kit_step);
            self.materials.kit_step = before.copied().unwrap_or_default();
        }
    }

    /// Where finished materials come from, if there are none for the pieces yet.
    pub fn has_materials(&self) -> bool {
        self.jobs.kept().any(|job| Item::of(job).is_some_and(|item| item.kind == Kind::Material))
    }
}
