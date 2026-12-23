//! Files for a game engine. The 3D page and the Materials page share how the user wants them.

use std::path::PathBuf;

use lp_core::api::{Command, Export};
use lp_core::{ExportProfile, JobId};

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
}

/// The backend saves profile and folder once an export has worked.
#[derive(Default)]
pub struct Exports {
    pub profile: ExportProfile,
    pub folder: String,
    pub last: Option<Exported>,
}

impl State {
    pub(super) fn update_exports(&mut self, message: Message, effects: &mut Vec<Effect>) {
        let exports = &mut self.exports;
        match message {
            Message::Profile(profile) => exports.profile = profile,
            Message::Folder(text) => exports.folder = text,
            Message::PickFolder => effects.push(Effect::PickFolder(self.export_folder())),
            Message::FolderPicked(folder) => exports.folder = folder.to_string_lossy().into_owned(),
        }
    }

    pub(super) fn restore_exports(&mut self) {
        self.exports.profile = self.settings.export_profile;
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

    /// What became of the last export of what is on the page.
    pub fn export_state(&self) -> Option<&ExportState> {
        let last = self.exports.last.as_ref()?;
        (Some(last.job) == self.exportable()).then_some(&last.state)
    }

    pub(super) fn export(&mut self, replace: bool, effects: &mut Vec<Effect>) {
        let (Some(job), Some(folder)) = (self.exportable(), self.export_folder()) else { return };
        let profile = self.exports.profile;
        self.exports.last = Some(Exported { job, profile, state: ExportState::Working });
        effects.push(Effect::Send(Command::Export { job, profile, folder, replace }));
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
