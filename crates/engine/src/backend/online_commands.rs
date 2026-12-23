//! Searching for models online, and the hosts with their keys.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use lp_core::api::{Event, NoticeLevel};
use lp_core::online::{CATALOG_HOST, OnlineCursor, OnlinePage, OnlineQuery};
use lp_core::{HostInfo, HostSetting, Secret, Settings};
use tokio::sync::Semaphore;
use tokio::task::AbortHandle;

use super::{Backend, Message};
use crate::civitai;
use crate::hosts::{Host, clean_key, is_built_in, normalize};
use crate::online;

const PARALLEL_PICTURES: usize = 6;

pub struct OnlineWork {
    request: Option<AbortHandle>,
    /// Addresses from the pages of this session. Others are not loaded.
    pictures: Arc<Mutex<HashSet<String>>>,
    slots: Arc<Semaphore>,
}

impl Default for OnlineWork {
    fn default() -> Self {
        let slots = Arc::new(Semaphore::new(PARALLEL_PICTURES));
        Self { request: None, pictures: Arc::default(), slots }
    }
}

impl Backend {
    pub(super) fn search_online(
        &mut self,
        request: u64,
        query: OnlineQuery,
        cursor: Option<OnlineCursor>,
    ) {
        let mut hosts = self.search_hosts();
        if let Some(wanted) = &query.host {
            hosts.retain(|host| host.name == *wanted);
        }
        let (web, adult) = (self.web.clone(), self.settings.show_adult);
        self.answer_online(request, async move {
            if hosts.is_empty() {
                return Err("Switch on a host in Settings first.".into());
            }
            if query.families.is_empty() {
                return Err("Choose at least one model family first.".into());
            }
            online::search(&web, &hosts, &query, cursor.as_ref(), adult).await
        });
    }

    pub(super) fn open_link(&mut self, request: u64, link: &str) {
        let found = civitai::read_link(link)
            .ok_or_else(|| {
                "This is not a link to a model. Copy the address of a model's page, for example \
                 from civitai.com."
                    .to_owned()
            })
            .and_then(|link| match self.known_host(&link.host) {
                Some(host) => Ok((host, link.target)),
                None => Err(format!("Add {} to the hosts in Settings first.", link.host)),
            });
        let (web, adult) = (self.web.clone(), self.settings.show_adult);
        self.answer_online(request, async move {
            let (host, target) = found?;
            online::open_link(&web, &host, target, adult).await
        });
    }

    /// Replaces the request before it, which then gets no answer.
    fn answer_online(
        &mut self,
        request: u64,
        work: impl Future<Output = Result<OnlinePage, String>> + Send + 'static,
    ) {
        if let Some(earlier) = self.online_work.request.take() {
            earlier.abort();
        }
        let (events, pictures) = (self.events.clone(), self.online_work.pictures.clone());
        self.online_work.request = Some(self.spawn(async move {
            let result = work.await;
            for model in result.iter().flat_map(|page| &page.models) {
                let previews = model.versions.iter().flat_map(|version| &version.previews);
                let mut known = pictures.lock().expect("picture lock");
                known.extend(previews.map(|picture| picture.url.clone()));
            }
            let _ = events.send(Event::Online { request, result });
        }));
    }

    pub(super) fn load_online_image(&mut self, url: String) {
        if !self.online_work.pictures.lock().expect("picture lock").contains(&url) {
            tracing::warn!("a picture was requested that is not part of a search result");
            return self.send(Event::OnlineImage { url, image: None });
        }
        let (web, events) = (self.web.clone(), self.events.clone());
        let slots = self.online_work.slots.clone();
        let cache = self.paths.cache().join("online-pictures");
        self.spawn(async move {
            let _slot = slots.acquire().await;
            let image = online::load_picture(&web, &cache, &url).await;
            let _ = events.send(Event::OnlineImage { url, image });
        });
    }

    // --- Hosts ---

    pub(super) fn host(&self, name: &str) -> Host {
        Host { name: name.to_owned(), key: self.keys.get(name).cloned() }
    }

    /// The hosts that are switched on, in the order of the settings.
    pub(super) fn search_hosts(&self) -> Vec<Host> {
        let hosts = self.settings.hosts.iter().filter(|host| host.enabled);
        hosts.map(|host| self.host(&host.host)).collect()
    }

    pub(super) fn host_infos(&self) -> Vec<HostInfo> {
        let info = |name: &str, enabled, searchable| HostInfo {
            host: name.to_owned(),
            enabled,
            built_in: is_built_in(name) || name == CATALOG_HOST,
            has_key: self.keys.get(name).is_some(),
            searchable,
        };
        let hosts = self.settings.hosts.iter().map(|host| info(&host.host, host.enabled, true));
        hosts.chain([info(CATALOG_HOST, true, false)]).collect()
    }

    pub(super) fn add_host(&mut self, input: &str, key: Option<Secret>) {
        let checked = normalize(input).and_then(|name| {
            if name == CATALOG_HOST {
                return Err(format!("{name} cannot be searched. It only needs a key."));
            }
            Ok(Host { name, key: key.map_or(Ok(None), clean_key)? })
        });
        let host = match checked {
            Ok(host) => host,
            Err(problem) => {
                let host = input.trim().to_owned();
                return self.send(Event::HostChecked { host, result: Err(problem) });
            }
        };
        let (web, inbox) = (self.web.clone(), self.inbox.clone());
        self.spawn(async move {
            let result = online::check_host(&web, &host).await;
            let _ = inbox.send(Message::HostChecked(host, result));
        });
    }

    pub(super) fn host_checked(&mut self, host: Host, result: Result<(), String>) {
        if result.is_ok() {
            let mut hosts = self.settings.hosts.clone();
            match hosts.iter_mut().find(|known| known.host == host.name) {
                Some(known) => known.enabled = true,
                None => hosts.push(HostSetting { host: host.name.clone(), enabled: true }),
            }
            if let Some(key) = host.key {
                self.save_key(&host.name, Some(key));
            }
            self.save_settings(Settings { hosts, ..self.settings.clone() });
            self.send(Event::Hosts(self.host_infos()));
        }
        self.send(Event::HostChecked { host: host.name, result });
    }

    pub(super) fn remove_host(&mut self, name: &str) {
        if is_built_in(name) || name == CATALOG_HOST {
            let text = format!("{name} is always part of the list and cannot be removed.");
            return self.notice(NoticeLevel::Info, text);
        }
        let mut hosts = self.settings.hosts.clone();
        hosts.retain(|host| host.host != name);
        self.save_key(name, None);
        self.save_settings(Settings { hosts, ..self.settings.clone() });
        self.send(Event::Hosts(self.host_infos()));
    }

    pub(super) fn set_host_key(&mut self, name: &str, key: Option<Secret>) {
        if name != CATALOG_HOST && self.known_host(name).is_none() {
            let text = format!("{name} is not in the list of hosts. Add it first.");
            return self.notice(NoticeLevel::Warning, text);
        }
        match key.map_or(Ok(None), clean_key) {
            Ok(key) => self.save_key(name, key),
            Err(problem) => self.notice(NoticeLevel::Warning, problem),
        }
        self.send(Event::Hosts(self.host_infos()));
    }

    fn save_key(&mut self, name: &str, key: Option<Secret>) {
        if let Err(e) = self.keys.set(name, key) {
            self.notice(NoticeLevel::Error, format!("The API key could not be saved: {e}"));
        }
    }
}
