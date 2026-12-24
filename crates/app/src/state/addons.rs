//! Installed LoRAs and checkpoints, and the downloads of new ones.

use std::collections::HashMap;

use iced::Size;
use lp_core::api::{Command, ModelState};
use lp_core::{Addon, AddonKind, AddonSource, Family};

use super::create::LORA_STRENGTH;
use super::grid::{Cells, Grid};
use super::online::{self, Online};

pub const CELLS: Cells = online::CELLS;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Installed,
    Online,
    /// Makes new LoRAs from the user's pictures.
    Own,
}

/// Identifies an add-on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Id {
    pub kind: AddonKind,
    pub file: String,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tab(Tab),
    Search(String),
    Kind(Option<AddonKind>),
    Select(Option<Id>),
    Name(String),
    Family(Family),
    Words(String),
    Strength(i32),
    Save,
    Discard,
    Favourite(Id),
    Scrolled(f32),
    Resized(Size),
    Online(online::Message),
}

/// Changes to the selected add-on that are not saved yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub name: String,
    pub family: Option<Family>,
    /// Separated by commas.
    pub words: String,
    /// In hundredths.
    pub strength: i32,
}

impl Draft {
    fn of(addon: &Addon) -> Self {
        Self {
            name: addon.name.clone(),
            family: addon.family.clone(),
            words: addon.trigger_words.join(", "),
            strength: (addon.strength * 100.0).round() as i32,
        }
    }

    fn apply(&self, addon: &Addon) -> Addon {
        let same_words = self.words == addon.trigger_words.join(", ");
        let words = || {
            let words = self.words.split(',').map(str::trim).filter(|word| !word.is_empty());
            words.map(str::to_owned).collect()
        };
        let name = self.name.trim();
        Addon {
            name: if name.is_empty() { addon.name.clone() } else { name.to_owned() },
            family: self.family.clone(),
            // Words from the source can contain commas themselves.
            trigger_words: if same_words { addon.trigger_words.clone() } else { words() },
            strength: self.strength as f32 / 100.0,
            ..addon.clone()
        }
    }
}

#[derive(Default)]
pub struct Addons {
    pub list: Vec<Addon>,
    pub tab: Tab,
    pub search: String,
    pub kind: Option<AddonKind>,
    pub selected: Option<Id>,
    pub draft: Option<Draft>,
    pub grid: Grid,
    /// Downloads from search results.
    pub downloads: HashMap<AddonSource, ModelState>,
    pub online: Online,
    /// Names of files that are being copied into the models folder.
    pub importing: Vec<String>,
}

impl Addons {
    /// The flag tells that the visible list has to start at the top again.
    pub fn update(&mut self, message: Message, current: &Family) -> (Option<Command>, bool) {
        match message {
            Message::Tab(tab) => {
                self.tab = tab;
                self.grid.offset = 0.0;
                self.online.grid.offset = 0.0;
                return (None, true);
            }
            Message::Search(text) => {
                self.search = text;
                self.grid.offset = 0.0;
                return (None, true);
            }
            Message::Kind(kind) => {
                self.kind = kind;
                self.grid.offset = 0.0;
                return (None, true);
            }
            Message::Select(id) => self.select(id),
            Message::Name(name) => self.edit(|draft| draft.name = name),
            Message::Family(family) => {
                self.edit(|draft| draft.family = Some(family));
                // An answer to a question, so it does not need another click.
                if self.open().is_some_and(|addon| addon.family.is_none()) {
                    return (self.save(), false);
                }
            }
            Message::Words(words) => self.edit(|draft| draft.words = words),
            Message::Strength(strength) => {
                let strength = strength.clamp(*LORA_STRENGTH.start(), *LORA_STRENGTH.end());
                self.edit(|draft| draft.strength = strength);
            }
            Message::Save => return (self.save(), false),
            Message::Discard => self.draft = self.open().map(Draft::of),
            Message::Favourite(id) => {
                let changed = self
                    .find(&id)
                    .map(|addon| Addon { favourite: !addon.favourite, ..addon.clone() });
                return (changed.map(Command::UpdateAddon), false);
            }
            Message::Scrolled(offset) => self.grid.offset = offset,
            Message::Resized(area) => self.grid.area = area,
            Message::Online(message) => return self.online.update(message, current),
        }
        (None, false)
    }

    fn edit(&mut self, change: impl FnOnce(&mut Draft)) {
        if let Some(draft) = &mut self.draft {
            change(draft);
        }
    }

    fn save(&mut self) -> Option<Command> {
        let changed = self.draft.as_ref()?.apply(self.open()?);
        self.draft = Some(Draft::of(&changed));
        Some(Command::UpdateAddon(changed))
    }

    pub fn select(&mut self, id: Option<Id>) {
        self.selected = id;
        self.draft = self.open().map(Draft::of);
    }

    pub fn has_changes(&self) -> bool {
        match (&self.draft, self.open()) {
            (Some(draft), Some(addon)) => draft.apply(addon) != *addon,
            _ => false,
        }
    }

    pub fn find(&self, id: &Id) -> Option<&Addon> {
        self.list.iter().find(|addon| addon.kind == id.kind && addon.file == id.file)
    }

    /// The add-on in the detail panel.
    pub fn open(&self) -> Option<&Addon> {
        self.selected.as_ref().and_then(|id| self.find(id))
    }

    pub fn put(&mut self, addon: Addon) {
        let id = Id { kind: addon.kind, file: addon.file.clone() };
        let untouched = !self.has_changes();
        match self.list.iter_mut().find(|a| a.kind == addon.kind && a.file == addon.file) {
            Some(known) => *known = addon,
            None => {
                self.list.push(addon);
                self.import_ended();
            }
        }
        // What the user is typing must not be overwritten.
        if self.selected.as_ref() == Some(&id) && untouched {
            self.select(Some(id));
        }
    }

    /// Imports report no progress. They end with a new add-on or with a notice.
    pub fn import_ended(&mut self) {
        if !self.importing.is_empty() {
            self.importing.remove(0);
        }
    }

    pub fn remove(&mut self, id: &Id) {
        self.list.retain(|addon| addon.kind != id.kind || addon.file != id.file);
        if self.selected.as_ref() == Some(id) {
            self.select(None);
        }
    }

    /// Add-ons that pass the filters: favourites first, then by name.
    pub fn shown(&self) -> Vec<&Addon> {
        let words: Vec<String> = self.search.split_whitespace().map(str::to_lowercase).collect();
        let fits = |addon: &&Addon| {
            let text = || format!("{} {} {}", addon.name, addon.file, addon.tags.join(" "));
            self.kind.is_none_or(|kind| addon.kind == kind)
                && (words.is_empty() || {
                    let text = text().to_lowercase();
                    words.iter().all(|word| text.contains(word))
                })
        };
        let mut shown: Vec<&Addon> = self.list.iter().filter(fits).collect();
        shown.sort_by_cached_key(|addon| (!addon.favourite, addon.name.to_lowercase()));
        shown
    }

    /// Whether exactly this file is installed, wherever it came from.
    pub fn is_installed(&self, sha256: &str) -> bool {
        self.list.iter().any(|addon| addon.sha256.as_deref() == Some(sha256))
    }
}
