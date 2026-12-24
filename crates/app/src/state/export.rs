//! Files for a game engine. The 3D page and the Materials page share how the user wants them.

use std::path::PathBuf;

use lp_core::api::{Command, Export};
use lp_core::{ExportProfile, JobId, Movement};

use super::studio::asset::Asset;
use super::{Dialog, Effect, Page, State};

#[derive(Debug, Clone, PartialEq)]
pub enum ExportState {
    Working,
    Done { folder: PathBuf, files: Vec<PathBuf> },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Exported {
    pub job: JobId,
    pub profile: ExportProfile,
    pub state: ExportState,
}

#[derive(Debug, Clone)]
pub enum Message {
    Profile(ExportProfile),
    Folder(String),
    PickFolder,
    FolderPicked(PathBuf),
    /// Whether characters get this movement.
    Movement(&'static Movement, bool),
    /// All movements, or none.
    Movements(bool),
}

/// The backend saves all but the last export once one has worked.
#[derive(Default)]
pub struct Exports {
    pub profile: ExportProfile,
    pub folder: String,
    movements: Vec<&'static Movement>,
    pub last: Option<Exported>,
}

impl Exports {
    /// Those that characters get, in the order in which they are listed.
    pub fn movements(&self) -> &[&'static Movement] {
        &self.movements
    }

    fn choose(&mut self, is_chosen: impl Fn(&'static Movement) -> bool) {
        self.movements = Movement::all().iter().filter(|movement| is_chosen(movement)).collect();
    }
}

impl State {
    pub(super) fn update_exports(&mut self, message: Message, effects: &mut Vec<Effect>) {
        let exports = &mut self.exports;
        match message {
            Message::Profile(profile) => exports.profile = profile,
            Message::Folder(text) => exports.folder = text,
            Message::PickFolder => effects.push(Effect::PickFolder(self.export_folder())),
            Message::FolderPicked(folder) => exports.folder = folder.to_string_lossy().into_owned(),
            Message::Movement(movement, with) => {
                let before = std::mem::take(&mut exports.movements);
                exports.choose(|m| if m == movement { with } else { before.contains(&m) });
            }
            Message::Movements(all) => exports.choose(|_| all),
        }
    }

    pub(super) fn restore_exports(&mut self) {
        self.exports.profile = self.settings.export_profile;
        let chosen = &self.settings.export_movements;
        self.exports.choose(|movement| chosen.contains(&movement.id));
        if let Some(folder) = &self.settings.export_folder {
            self.exports.folder = folder.to_string_lossy().into_owned();
        }
    }

    /// The folder that was chosen for exports, if it can be one.
    pub fn export_folder(&self) -> Option<PathBuf> {
        let text = self.exports.folder.trim().trim_matches(['"', '\'']);
        let text = text.strip_prefix("file://").unwrap_or(text);
        let folder = PathBuf::from(text);
        folder.is_absolute().then_some(folder)
    }

    /// The job whose result the open page exports.
    pub fn exportable(&self) -> Option<JobId> {
        match self.page {
            Page::Studio => self.studio.exported(),
            Page::Materials => self.materials.exportable(),
            _ => None,
        }
    }

    /// Whether the open page exports a character with its skeleton.
    pub fn exports_character(&self) -> bool {
        let job = self.exportable().and_then(|id| self.jobs.get(id));
        job.and_then(Asset::of).is_some_and(|asset| asset.is_rigged())
    }

    /// What became of the last export of what is on the page.
    pub fn export_state(&self) -> Option<&ExportState> {
        let last = self.exports.last.as_ref()?;
        (Some(last.job) == self.exportable()).then_some(&last.state)
    }

    pub(super) fn export(&mut self, replace: bool, effects: &mut Vec<Effect>) {
        let (Some(job), Some(folder)) = (self.exportable(), self.export_folder()) else { return };
        let profile = self.exports.profile;
        self.exports.last = Some(Exported { job, profile, state: ExportState::Working });
        let chosen = self.exports.movements.iter().filter(|_| self.exports_character());
        let movements = chosen.map(|movement| movement.id.clone()).collect();
        let command = Command::Export { job, profile, folder, movements, replace };
        effects.push(Effect::Send(command));
    }

    pub(super) fn exported(
        &mut self,
        job: JobId,
        profile: ExportProfile,
        result: Export,
        effects: &mut Vec<Effect>,
    ) {
        let on_page = self.exportable() == Some(job);
        let Some(export) = &mut self.exports.last else { return };
        if (export.job, export.profile) != (job, profile) {
            return;
        }
        export.state = match result {
            Export::Done { folder, files } => ExportState::Done { folder, files },
            Export::Failed(problem) => ExportState::Failed(problem),
            Export::Exists(folder) if self.dialog.is_none() && on_page => {
                self.exports.last = None;
                self.ask(Dialog::ReplaceExport(folder), effects);
                return;
            }
            Export::Exists(folder) => ExportState::Failed(format!(
                "There is an earlier export in {}. Export again to replace it.",
                folder.display()
            )),
        };
    }
}
