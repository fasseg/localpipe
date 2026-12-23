//! Searching for LoRAs and checkpoints. Nothing is sent before the user asks for it.

use iced::Size;
use lp_core::api::Command;
use lp_core::online::{OnlineCursor, OnlinePage, OnlineQuery, OnlineSort};
use lp_core::{AddonKind, Family, OnlineModel, OnlineVersion};

use super::grid::{Cells, Grid};
use crate::format::plain;

pub const CELLS: Cells =
    Cells { min_width: 176.0, footer: 58.0, ratio: 1.15, gap: 12.0, padding: 16.0 };
/// More would make the version list useless, and the numbers come from outside.
const MAX_VERSIONS: usize = 60;
const MAX_WORDS: usize = 40;

/// The adult filter can empty whole pages, so more are loaded until about this many are shown.
const SCREENFUL: usize = 18;
/// Pages that one action of the user loads at most.
const MAX_PAGES: u32 = 4;

/// Which models the results are made for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Families {
    One(Family),
    AnySdxl,
}

impl Families {
    pub const ALL: [Self; 7] = [
        Self::One(Family::ZImage),
        Self::One(Family::QwenImage2),
        Self::One(Family::Flux3Klein),
        Self::AnySdxl,
        Self::One(Family::Sdxl),
        Self::One(Family::Pony),
        Self::One(Family::Illustrious),
    ];

    pub fn name(&self) -> &str {
        match self {
            Self::One(Family::Sdxl) => "SDXL only",
            Self::One(family) => family.name(),
            Self::AnySdxl => "All SDXL models",
        }
    }

    fn list(&self) -> Vec<Family> {
        match self {
            Self::One(family) => vec![family.clone()],
            Self::AnySdxl => vec![Family::Sdxl, Family::Pony, Family::Illustrious],
        }
    }

    /// Checkpoints of other families cannot be used here.
    pub fn suits(&self, kind: AddonKind) -> bool {
        match (kind, self) {
            (AddonKind::Lora, _) | (_, Self::AnySdxl) => true,
            (AddonKind::Checkpoint, Self::One(family)) => family.is_sdxl(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Text(String),
    Kind(AddonKind),
    Families(Families),
    Sort(OnlineSort),
    Host(Option<String>),
    Search,
    More,
    Link(String),
    OpenLink,
    Select(usize),
    Close,
    Version(usize),
    Scrolled(f32),
    Resized(Size),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Status {
    /// Nothing was searched yet.
    #[default]
    Idle,
    Searching,
    LoadingMore,
    Done,
    Failed(String),
}

#[derive(Default)]
pub struct Online {
    pub text: String,
    pub kind: Option<AddonKind>,
    /// `None` follows the model on the Create page.
    families: Option<Families>,
    pub sort: OnlineSort,
    pub host: Option<String>,
    pub link: String,

    /// Number of the newest request. Answers to older ones are ignored.
    pub request: u64,
    pub status: Status,
    /// What the results belong to. `None` for a pasted link.
    query: Option<OnlineQuery>,
    pub models: Vec<OnlineModel>,
    pub next: Option<OnlineCursor>,
    pub hidden: u32,
    pub problems: Vec<(String, String)>,

    /// Pages that still may be loaded without asking, and how many results are enough.
    automatic: (u32, usize),

    pub selected: Option<usize>,
    pub version: usize,
    pub grid: Grid,
}

impl Online {
    pub fn kind(&self) -> AddonKind {
        self.kind.unwrap_or(AddonKind::Lora)
    }

    /// `current` is the family of the model on the Create page.
    pub fn families(&self, current: &Family) -> Families {
        let default = Families::One(current.clone());
        let chosen = self.families.clone().unwrap_or(default);
        if chosen.suits(self.kind()) { chosen } else { Families::AnySdxl }
    }

    /// The flag tells that the results were replaced, so the list has to start at the top.
    pub fn update(&mut self, message: Message, current: &Family) -> (Option<Command>, bool) {
        match message {
            Message::Text(text) => self.text = text,
            Message::Kind(kind) => {
                self.kind = Some(kind);
                return self.again(current);
            }
            Message::Families(families) => {
                self.families = Some(families);
                return self.again(current);
            }
            Message::Sort(sort) => {
                self.sort = sort;
                return self.again(current);
            }
            Message::Host(host) => {
                self.host = host;
                return self.again(current);
            }
            Message::Search => return self.search(current),
            Message::More => {
                if matches!(self.status, Status::Searching | Status::LoadingMore) {
                    return (None, false);
                }
                self.automatic = (MAX_PAGES - 1, self.models.len() + SCREENFUL);
                return (self.next_page(), false);
            }
            Message::Link(link) => self.link = link,
            Message::OpenLink => {
                let link = self.link.trim().to_owned();
                if link.is_empty() {
                    return (None, false);
                }
                self.start(None);
                return (Some(Command::OpenLink { request: self.request, link }), true);
            }
            Message::Select(index) => (self.selected, self.version) = (Some(index), 0),
            Message::Close => self.selected = None,
            Message::Version(version) => self.version = version,
            Message::Scrolled(offset) => self.grid.offset = offset,
            Message::Resized(area) => self.grid.area = area,
        }
        (None, false)
    }

    /// Changing a filter repeats a search, but never starts the first one.
    fn again(&mut self, current: &Family) -> (Option<Command>, bool) {
        if self.query.is_some() { self.search(current) } else { (None, false) }
    }

    fn search(&mut self, current: &Family) -> (Option<Command>, bool) {
        let query = OnlineQuery {
            kind: self.kind(),
            text: self.text.trim().to_owned(),
            families: self.families(current).list(),
            sort: self.sort,
            host: self.host.clone(),
        };
        self.start(Some(query.clone()));
        let command = Command::SearchOnline { request: self.request, query, cursor: None };
        (Some(command), true)
    }

    fn next_page(&mut self) -> Option<Command> {
        let (query, cursor) = (self.query.clone()?, Some(self.next.clone()?));
        self.status = Status::LoadingMore;
        self.request += 1;
        Some(Command::SearchOnline { request: self.request, query, cursor })
    }

    fn start(&mut self, query: Option<OnlineQuery>) {
        self.request += 1;
        self.automatic = (MAX_PAGES - 1, SCREENFUL);
        self.status = Status::Searching;
        self.query = query;
        self.models.clear();
        self.problems.clear();
        (self.next, self.hidden, self.selected) = (None, 0, None);
        self.grid.offset = 0.0;
    }

    /// Returns the request for another page if this one did not fill the screen.
    pub fn answered(
        &mut self,
        request: u64,
        result: Result<OnlinePage, String>,
    ) -> Option<Command> {
        if request != self.request {
            return None;
        }
        let page = match result {
            Ok(page) => page,
            Err(problem) => {
                self.status = Status::Failed(plain(&problem, 300));
                return None;
            }
        };
        self.status = Status::Done;
        self.next = page.next;
        self.hidden += page.hidden;
        let problem = |(host, text): (String, String)| (plain(&host, 60), plain(&text, 200));
        for (host, text) in page.problems.into_iter().map(problem) {
            self.problems.retain(|(known, _)| *known != host);
            self.problems.push((host, text));
        }
        for model in page.models.into_iter().filter(|model| !model.versions.is_empty()) {
            // Pages can overlap, and two sites can offer the same file.
            let is_same = |known: &OnlineModel| {
                (known.id == model.id && known.host == model.host)
                    || known.versions[0].sha256 == model.versions[0].sha256
            };
            if !self.models.iter().any(is_same) {
                self.models.push(bounded(model));
            }
        }
        // Whoever pastes a link wants to see that model.
        if self.query.is_none() && !self.models.is_empty() {
            (self.selected, self.version) = (Some(0), 0);
        }
        let (pages, enough) = self.automatic;
        if pages > 0 && self.models.len() < enough && self.next.is_some() {
            self.automatic.0 = pages - 1;
            return self.next_page();
        }
        None
    }

    pub fn open(&self) -> Option<(&OnlineModel, &OnlineVersion)> {
        let model = self.models.get(self.selected?)?;
        Some((model, model.versions.get(self.version).or(model.versions.first())?))
    }
}

/// Everything in a result was written by strangers.
fn bounded(mut model: OnlineModel) -> OnlineModel {
    model.name = plain(&model.name, 120);
    model.creator = model.creator.map(|name| plain(&name, 60));
    model.description = plain(&model.description, 1_200);
    model.tags.truncate(12);
    model.versions.truncate(MAX_VERSIONS);
    for version in &mut model.versions {
        version.name = plain(&version.name, 60);
        version.trigger_words.truncate(MAX_WORDS);
        for word in &mut version.trigger_words {
            *word = plain(word, 200);
        }
        version.previews.truncate(8);
    }
    model
}
