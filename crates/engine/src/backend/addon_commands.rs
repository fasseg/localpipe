//! LoRAs and checkpoints: finding, identifying, importing, downloading and deleting them.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use lp_core::api::{Event, ModelState, NoticeLevel};
use lp_core::{Addon, AddonKind, AddonSource, OnlineModel};

use super::{Backend, Message};
use crate::addons::{self, Key, Scan};
use crate::download::{AddonOrder, DownloadEvent, Item, Request};
use crate::hosts::Host;
use crate::online::{self, Details};
use crate::safetensors::Header;
use crate::{civitai, files};

/// Work on the files that is going on or waiting.
#[derive(Default)]
pub struct AddonWork {
    scanning: bool,
    scan_again: bool,
    /// Tell the user about files that cannot be used.
    explain: bool,
    hashing: bool,
    /// Not tried again until they change.
    unreadable: HashSet<Key>,
    /// Will be looked up as soon as their hash is known.
    to_identify: Vec<Key>,
}

/// The answer to a lookup, together with what the file says about itself.
pub struct Identified {
    key: Key,
    result: Result<Option<Details>, String>,
    header: Option<Header>,
    preview: Option<PathBuf>,
}

impl Backend {
    // --- Files on disk ---

    pub(super) fn rescan_addons(&mut self, explain: bool) {
        self.addon_work.explain |= explain;
        if self.addon_work.scanning {
            self.addon_work.scan_again = true;
            return;
        }
        self.addon_work.scanning = true;
        let (models, catalog) = (self.paths.models(), self.catalog.clone());
        let (known, inbox) = (self.addons.clone(), self.inbox.clone());
        self.tasks.spawn_blocking(move || {
            let _ = inbox.send(Message::Scanned(addons::scan(&models, &catalog, &known)));
        });
    }

    /// The scan may be a little older than what is known now, so the files decide.
    pub(super) fn scanned(&mut self, scan: Scan) {
        self.addon_work.scanning = false;
        let models = self.paths.models();
        let exists = |(kind, file): &Key| addons::path(&models, *kind, file).is_file();
        let found: HashSet<Key> = scan.addons.iter().map(addons::key).collect();
        let gone: Vec<Key> = self
            .addons
            .iter()
            .filter(|(key, addon)| !found.contains(key) && (addon.from_catalog || !exists(key)))
            .map(|(key, _)| key.clone())
            .collect();
        for key in gone {
            self.forget_addon(&key);
        }
        for addon in scan.addons {
            let key = addons::key(&addon);
            let known = self.addons.get(&key);
            let is_same = |known: &Addon| {
                (known.size, known.from_catalog) == (addon.size, addon.from_catalog)
            };
            if known.is_none_or(|known| !is_same(known)) && exists(&key) {
                self.addon_work.unreadable.remove(&key);
                self.keep_addon(addon);
            }
        }
        if std::mem::take(&mut self.addon_work.explain) && !scan.unusable.is_empty() {
            let files = scan.unusable.join(", ");
            let text = format!("These files are damaged or not complete yet: {files}");
            self.notice(NoticeLevel::Warning, text);
        }
        if std::mem::take(&mut self.addon_work.scan_again) {
            self.rescan_addons(false);
        }
        self.start_next_hash();
    }

    /// Saves an add-on that is new or was replaced. The user's own choices stay.
    pub(super) fn keep_addon(&mut self, addon: Addon) {
        let addon = match self.addons.get(&addons::key(&addon)) {
            Some(Addon { favourite, strength, .. }) => {
                Addon { favourite: *favourite, strength: *strength, ..addon }
            }
            None => addon,
        };
        self.save_addon(addon);
    }

    fn save_addon(&mut self, addon: Addon) {
        self.stored(self.store.save_addon(&addon));
        self.addons.insert(addons::key(&addon), addon.clone());
        self.send(Event::Addon(addon));
    }

    fn forget_addon(&mut self, key: &Key) {
        let Some(addon) = self.addons.remove(key) else { return };
        self.stored(self.store.delete_addon(key.0, &key.1));
        let preview = addon.preview.filter(|preview| {
            preview.starts_with(self.paths.addon_previews())
                && !self.addons.values().any(|other| other.preview.as_ref() == Some(preview))
        });
        if let Some(Err(e)) = preview.map(|preview| files::remove(&preview)) {
            tracing::warn!("a preview could not be deleted: {e}");
        }
        self.send(Event::AddonRemoved { kind: key.0, file: key.1.clone() });
        self.forget_kept(key);
    }

    /// Hashes one new file after the other, those the user waits for first.
    fn start_next_hash(&mut self) {
        if self.addon_work.hashing {
            return;
        }
        let needs_hash = |key: &&Key| {
            self.addons.get(*key).is_some_and(|addon| addon.sha256.is_none())
                && !self.addon_work.unreadable.contains(*key)
        };
        let wanted = self.addon_work.to_identify.iter();
        let Some(key) = wanted.chain(self.addons.keys()).find(needs_hash).cloned() else { return };
        self.addon_work.hashing = true;
        let path = addons::path(&self.paths.models(), key.0, &key.1);
        let (stopped, inbox) = (self.stop_tasks.subscribe(), self.inbox.clone());
        self.tasks.spawn_blocking(move || {
            let result = files::sha256(&path, &stopped);
            let _ = inbox.send(Message::Hashed(key, result));
        });
    }

    pub(super) fn hashed(&mut self, key: Key, result: io::Result<Option<String>>) {
        self.addon_work.hashing = false;
        let waiting = self.addon_work.to_identify.iter().position(|k| *k == key);
        let wanted = waiting.map(|index| self.addon_work.to_identify.remove(index)).is_some();
        if let Some(addon) = self.addons.get(&key).cloned() {
            let is_same =
                files::length(&addons::path(&self.paths.models(), key.0, &key.1)) == addon.size;
            match result {
                Ok(Some(hash)) if is_same => {
                    self.save_addon(Addon { sha256: Some(hash), ..addon });
                    if wanted {
                        self.identify_addon(key);
                    }
                }
                Ok(None) => {}
                changed_or_unreadable => {
                    if let Err(e) = &changed_or_unreadable {
                        tracing::warn!("{}: {e}", key.1);
                    }
                    if wanted {
                        let text = format!("{} could not be read. Try again later.", addon.name);
                        self.notice(NoticeLevel::Warning, text);
                    }
                    self.addon_work.unreadable.insert(key);
                    self.rescan_addons(false);
                }
            }
        }
        self.start_next_hash();
    }

    // --- Commands ---

    pub(super) fn import_addon(&mut self, kind: AddonKind, source: PathBuf) {
        let (paths, catalog) = (self.paths.clone(), self.catalog.clone());
        let (stopped, inbox) = (self.stop_tasks.subscribe(), self.inbox.clone());
        self.tasks.spawn_blocking(move || {
            let result = addons::import(&paths, &catalog, kind, &source, None, &stopped);
            let _ = inbox.send(Message::Imported(result));
        });
    }

    pub(super) fn imported(&mut self, result: Result<Option<Addon>, String>) {
        match result {
            Ok(Some(addon)) => {
                let key = addons::key(&addon);
                let same =
                    |known: &&Addon| known.sha256 == addon.sha256 && known.file != addon.file;
                if let Some(known) = self.addons.values().find(same) {
                    let text = format!("This file is already installed as \"{}\".", known.name);
                    self.notice(NoticeLevel::Info, text);
                    let _ = files::remove(&addons::path(&self.paths.models(), key.0, &key.1));
                    return self.rescan_addons(false);
                }
                self.keep_addon(addon);
                self.identify_addon(key);
            }
            Ok(None) => {}
            Err(message) => self.notice(NoticeLevel::Error, message),
        }
    }

    pub(super) fn identify_addon(&mut self, key: Key) {
        let Some(addon) = self.addons.get(&key).filter(|addon| !addon.from_catalog) else { return };
        let hosts = self.search_hosts();
        if hosts.is_empty() {
            let text = "Switch on a host in Settings to look up details of LoRAs and checkpoints.";
            return self.notice(NoticeLevel::Warning, text);
        }
        let Some(hash) = addon.sha256.clone() else {
            self.addon_work.unreadable.remove(&key);
            if !self.addon_work.to_identify.contains(&key) {
                self.addon_work.to_identify.push(key);
            }
            return self.start_next_hash();
        };
        let (web, inbox) = (self.web.clone(), self.inbox.clone());
        let previews = self.paths.addon_previews();
        let path = addons::path(&self.paths.models(), key.0, &key.1);
        self.spawn(async move {
            let result = online::identify(&web, &hosts, &hash).await;
            let picture =
                result.as_ref().ok().and_then(|details| details.as_ref()?.picture.clone());
            let preview = addons::save_preview(&web, &previews, picture, &hash).await;
            let header = Header::read(&path).ok();
            let answer = Identified { key, result, header, preview };
            let _ = inbox.send(Message::Identified(Box::new(answer)));
        });
    }

    pub(super) fn identified(&mut self, answer: Identified) {
        let Identified { key, result, header, preview } = answer;
        let Some(addon) = self.addons.get(&key).cloned() else { return };
        match result {
            Ok(Some(details)) => {
                let addon = addons::with_details(addon, details, header.as_ref());
                let preview = preview.or_else(|| addon.preview.clone());
                self.save_addon(Addon { preview, ..addon });
            }
            Ok(None) => {
                let text = format!(
                    "No host knows \"{}\". You can enter its details yourself.",
                    addon.name
                );
                self.notice(NoticeLevel::Info, text);
            }
            Err(message) => self.notice(NoticeLevel::Warning, message),
        }
    }

    /// Takes over only what a user can change.
    pub(super) fn update_addon(&mut self, changed: Addon) {
        let Some(known) = self.addons.get(&addons::key(&changed)).cloned() else { return };
        let clean = |texts: Vec<String>| -> Vec<String> {
            let texts = texts.iter().map(|text| text.trim().to_owned());
            texts.filter(|text| !text.is_empty()).collect()
        };
        let name = changed.name.trim();
        self.save_addon(Addon {
            name: if name.is_empty() { known.name } else { name.to_owned() },
            family: changed.family,
            trigger_words: clean(changed.trigger_words),
            tags: clean(changed.tags),
            favourite: changed.favourite,
            strength: if changed.strength.is_finite() { changed.strength } else { known.strength },
            ..known
        });
    }

    pub(super) fn delete_addon(&mut self, key: Key) {
        let Some(addon) = self.addons.get(&key).cloned() else { return };
        if addon.from_catalog {
            let text = format!("{} belongs to the app's models. Delete it there.", addon.name);
            return self.notice(NoticeLevel::Info, text);
        }
        if let Err(e) = files::remove(&addons::path(&self.paths.models(), key.0, &key.1)) {
            let text = format!("{} could not be deleted: {e}", addon.name);
            return self.notice(NoticeLevel::Error, text);
        }
        self.forget_addon(&key);
        if let Some(source) = addon.source {
            self.send(Event::AddonDownload { source, state: ModelState::Missing });
        }
    }

    // --- Downloads ---

    pub(super) fn download_addon(&mut self, model: OnlineModel, version: u64) {
        let Some(version) = model.versions.iter().find(|v| v.id == version).cloned() else {
            return;
        };
        let source = model.source(&version);
        let answer = |state| Event::AddonDownload { source: source.clone(), state };
        let Some(host) = self.known_host(&model.host) else {
            let message = format!("{} is not in the list of hosts any more.", model.host);
            return self.send(answer(ModelState::Failed { message }));
        };
        let installed = self.addons.values().find(|addon| {
            addon.sha256.as_ref().is_some_and(|hash| hash.eq_ignore_ascii_case(&version.sha256))
        });
        if let Some(addon) = installed {
            let text = format!("This file is already installed as \"{}\".", addon.name);
            self.notice(NoticeLevel::Info, text);
            return self.send(answer(ModelState::Installed));
        }
        if !civitai::is_family_usable(model.kind, &version.family) {
            let message = format!("Models for {} do not work in this app.", version.family.name());
            return self.send(answer(ModelState::Failed { message }));
        }
        if version.paid && host.key.is_none() {
            let message = format!(
                "This version must be bought on {}. After that, add an API key in Settings.",
                host.name
            );
            return self.send(answer(ModelState::Failed { message }));
        }
        let addon = Addon {
            kind: model.kind,
            file: String::new(),
            name: model.name,
            version: version.name,
            family: Some(version.family),
            size: version.size,
            sha256: None,
            trigger_words: version.trigger_words,
            tags: model.tags,
            preview: None,
            source: Some(source.clone()),
            sell_images: model.sell_images,
            favourite: false,
            strength: 1.0,
            adult: model.adult,
            from_catalog: false,
        };
        self.request_download(Request::Addon(Box::new(AddonOrder {
            host,
            source,
            addon,
            sha256: version.sha256.to_ascii_lowercase(),
            file_name: version.file_name,
            picture: version.previews.into_iter().next().map(|picture| picture.url),
        })));
    }

    pub(super) fn known_host(&self, name: &str) -> Option<Host> {
        let known = self.settings.hosts.iter().any(|host| host.host == name);
        known.then(|| self.host(name))
    }

    pub(super) fn download_event(&mut self, event: DownloadEvent) {
        match event {
            DownloadEvent::Addon(addon) => self.keep_addon(*addon),
            DownloadEvent::State(Item::Addon(source), state) => {
                self.send(Event::AddonDownload { source, state });
            }
            DownloadEvent::State(Item::Model(id), state) => {
                let is_resting = matches!(
                    state,
                    ModelState::Installed | ModelState::Missing | ModelState::Paused { .. }
                );
                // Such a model is also listed among the checkpoints.
                let is_listed = self.catalog.get(&id).is_some_and(|model| model.family.is_some());
                if is_resting && is_listed {
                    self.rescan_addons(false);
                }
                self.send(Event::Model { id, state });
            }
        }
    }

    pub(super) fn pause_addon(&self, source: AddonSource) {
        self.request_download(Request::Pause(Item::Addon(source)));
    }

    pub(super) fn cancel_addon(&self, source: AddonSource) {
        self.request_download(Request::Delete(Item::Addon(source)));
    }
}
