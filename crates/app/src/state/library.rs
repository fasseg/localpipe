//! All finished images and 3D models: what is shown, what is selected and where the user has scrolled to.

use std::collections::HashSet;

use iced::Size;
use iced::keyboard::Modifiers;
use lp_core::{Job, JobId};

use super::grid::{Cells, Grid};
use super::jobs::Jobs;
use super::made::{Made, is_model};
use super::materials::item::Item;
use super::workflow::Base;

pub const CELLS: Cells =
    Cells { min_width: 164.0, footer: 0.0, ratio: 1.0, gap: 8.0, padding: 16.0 };

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Show {
    #[default]
    All,
    Pictures,
    Models,
    /// Textures, materials and building pieces.
    Materials,
}

#[derive(Debug, Clone)]
pub enum Message {
    Search(String),
    Show(Show),
    Favourites,
    Model(Option<Base>),
    ClearFilters,
    /// Selects one, or more with Ctrl and Shift.
    Click(JobId),
    /// Adds to the selection or takes out of it.
    Mark(JobId),
    SelectAll,
    ClearSelection,
    Scrolled(f32),
    Resized(Size),
}

#[derive(Default)]
pub struct Library {
    pub search: String,
    pub show: Show,
    pub favourites: bool,
    pub model: Option<Base>,
    /// Results that pass the filters, newest first.
    pub shown: Vec<JobId>,
    pub total: usize,
    /// Models that made at least one image.
    pub models: Vec<Base>,
    /// In the order they were selected.
    pub selected: Vec<JobId>,
    /// Where a range starts that is extended with Shift.
    anchor: Option<JobId>,
    pub grid: Grid,
}

impl Library {
    /// Returns true if the list has changed, so it has to start at the top again.
    pub fn update(&mut self, message: Message, modifiers: Modifiers, jobs: &Jobs) -> bool {
        match message {
            Message::Search(text) => self.search = text,
            Message::Show(show) => {
                self.show = show;
                // Only pictures are told apart by the image model.
                if matches!(show, Show::Models | Show::Materials) {
                    self.model = None;
                }
            }
            Message::Favourites => self.favourites = !self.favourites,
            Message::Model(model) => self.model = model,
            Message::ClearFilters => {
                (self.search, self.favourites, self.model) = (String::new(), false, None);
                self.show = Show::All;
            }
            other => {
                match other {
                    Message::Click(id) => self.click(id, modifiers),
                    Message::Mark(id) => self.click(id, Modifiers::COMMAND),
                    Message::SelectAll => self.selected = self.shown.clone(),
                    Message::Scrolled(offset) => self.grid.offset = offset,
                    Message::Resized(area) => self.grid.area = area,
                    _ => self.selected.clear(),
                }
                return false;
            }
        }
        self.grid.offset = 0.0;
        self.refresh(jobs);
        true
    }

    fn click(&mut self, id: JobId, modifiers: Modifiers) {
        let place = |id| self.shown.iter().position(|known| *known == id);
        if modifiers.shift()
            && let (Some(from), Some(to)) = (self.anchor.and_then(place), place(id))
        {
            self.selected = self.shown[from.min(to)..=from.max(to)].to_vec();
            return;
        }
        self.anchor = Some(id);
        if !modifiers.command() {
            self.selected = vec![id];
        } else if self.selected.contains(&id) {
            self.selected.retain(|known| *known != id);
        } else {
            self.selected.push(id);
        }
    }

    /// Moves the selection by a number of pictures. Returns the index of the new one.
    pub fn step(&mut self, by: isize) -> Option<usize> {
        let last = self.shown.len().checked_sub(1)?;
        let current = self.selected.last().and_then(|id| self.shown.iter().position(|s| s == id));
        let next = match current {
            // Moving up from the first row must not jump to its start.
            Some(at) => at.checked_add_signed(by).filter(|at| *at <= last).unwrap_or(at),
            None => 0,
        };
        self.selected = vec![self.shown[next]];
        self.anchor = Some(self.shown[next]);
        Some(next)
    }

    /// Applies the filters again after the jobs or the filters have changed.
    pub fn refresh(&mut self, jobs: &Jobs) {
        let words: Vec<String> = self.search.split_whitespace().map(str::to_lowercase).collect();
        let (mut shown, mut models) = (Vec::new(), Vec::new());
        self.total = 0;
        for job in jobs.kept() {
            let base = Made::of(job).map(|made| made.base());
            self.total += 1;
            let is_shown = match self.show {
                Show::All => true,
                Show::Pictures => !is_model(job) && Item::of(job).is_none(),
                Show::Materials => Item::of(job).is_some(),
                Show::Models => is_model(job),
            };
            let fits = is_shown
                && (self.model.is_none() || self.model == base)
                && (!self.favourites || job.favourite)
                && (words.is_empty() || matches(job, &words));
            if fits {
                shown.push(job.id);
            }
            models.extend(base.filter(|base| !models.contains(base)));
        }
        (self.shown, self.models) = (shown, models);
        if !self.selected.is_empty() {
            let shown: HashSet<JobId> = self.shown.iter().copied().collect();
            self.selected.retain(|id| shown.contains(id));
        }
    }

    pub fn is_filtered(&self) -> bool {
        !self.search.trim().is_empty()
            || self.favourites
            || self.model.is_some()
            || self.show != Show::All
    }
}

fn matches(job: &Job, words: &[String]) -> bool {
    let full = Made::of(job).map_or("", |made| made.full_prompt());
    let written = job.spec.written_prompt.as_deref().unwrap_or(&job.spec.title);
    let text = format!("{full} {written}").to_lowercase();
    words.iter().all(|word| text.contains(word) || job.id.to_string() == *word)
}
