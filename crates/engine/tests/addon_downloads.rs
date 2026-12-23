//! Downloads of LoRAs from Civitai-compatible hosts, and of catalogue models behind a login.

#[path = "support/harness.rs"]
#[allow(dead_code)]
mod harness;
#[path = "support/http.rs"]
#[allow(dead_code)]
mod http;
#[path = "support/site.rs"]
#[allow(dead_code)]
mod site;

use std::path::PathBuf;
use std::time::Duration;

use harness::{Backend, Project, fast_options, safetensors, sha256};
use lp_core::api::{Command, Event, ModelState};
use lp_core::online::{OnlineQuery, OnlineSort};
use lp_core::{AddonKind, AddonSource, Family, OnlineModel, Secret};
use lp_engine::Options;
use site::{Answer, PICTURE, Site, use_hosts};

struct Shop {
    site: Site,
    storage: Site,
    project: Project,
    content: Vec<u8>,
}

/// A host with one LoRA, whose downloads are redirected to another server.
async fn shop(file_name: &str) -> Shop {
    let (site, storage) = (Site::start().await, Site::start().await);
    let content = safetensors("zimage", &["a"], 200_000);
    let mut model = site.model(7, "Paper", &content);
    model["modelVersions"][0]["files"][0]["name"] = file_name.into();
    site.search(&[model], None);
    site.on("/api/download/models/70", Answer::Redirect(storage.url("/file?signature=s1")));
    site.on("/width=450/", Answer::File(PICTURE.to_vec()));
    storage.on("/file", Answer::File(content.clone()));
    let project = Project::new();
    project.change_settings(|settings| use_hosts(settings, &[&site]));
    Shop { site, storage, project, content }
}

impl Shop {
    /// Starts the app and finds the LoRA.
    async fn open(&self) -> (Backend, OnlineModel) {
        let mut backend = Backend::start(&self.project);
        let query = OnlineQuery {
            kind: AddonKind::Lora,
            text: String::new(),
            families: vec![Family::ZImage],
            sort: OnlineSort::Newest,
            host: None,
        };
        backend.send(Command::SearchOnline { request: 1, query, cursor: None });
        let page = backend
            .wait(
                |e| if let Event::Online { result, .. } = e { Some(result.clone()) } else { None },
            )
            .await;
        (backend, page.unwrap().models.remove(0))
    }

    fn source(&self) -> AddonSource {
        AddonSource { host: self.site.host.clone(), model: 7, version: 70 }
    }

    fn loras(&self) -> PathBuf {
        self.project.paths.models().join("loras")
    }

    fn files(&self) -> Vec<String> {
        let mut files: Vec<String> = std::fs::read_dir(self.loras())
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        files
    }

    async fn partial(&self, size: u64) {
        let arrived = async {
            let partial = || self.files().into_iter().find(|file| file.ends_with(".part"));
            let length = |file| std::fs::metadata(self.loras().join(file)).map_or(0, |m| m.len());
            while partial().map_or(0, length) < size {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), arrived).await.unwrap();
    }
}

fn download(model: &OnlineModel) -> Command {
    Command::DownloadAddon { model: Box::new(model.clone()), version: 70 }
}

async fn state(backend: &mut Backend, matches: impl Fn(&ModelState) -> bool) -> ModelState {
    backend
        .wait(|e| match e {
            Event::AddonDownload { state, .. } if matches(state) => Some(state.clone()),
            _ => None,
        })
        .await
}

async fn failure(backend: &mut Backend) -> String {
    match state(backend, |state| matches!(state, ModelState::Failed { .. })).await {
        ModelState::Failed { message } => message,
        _ => unreachable!(),
    }
}

fn installed(state: &ModelState) -> bool {
    *state == ModelState::Installed
}

#[tokio::test]
async fn a_download_follows_the_redirect_without_the_key_and_keeps_the_details() {
    let shop = shop("paper.safetensors").await;
    let (mut backend, model) = shop.open().await;
    let key = Some(Secret("secret".into()));
    backend.send(Command::SetHostKey { host: shop.site.host.clone(), key });
    backend.send(download(&model));
    let addon = backend.addon("paper.safetensors", |a| a.source.is_some()).await;
    state(&mut backend, installed).await;
    assert_eq!((addon.name.as_str(), addon.source.clone()), ("Paper", Some(shop.source())));
    assert_eq!(addon.sha256, Some(sha256(&shop.content)));
    assert_eq!((addon.trigger_words, addon.family), (vec!["trigger".into()], Some(Family::ZImage)));
    assert_eq!(std::fs::read(addon.preview.unwrap()).unwrap(), PICTURE);
    assert_eq!(std::fs::read(shop.loras().join("paper.safetensors")).unwrap(), shop.content);
    assert_eq!(shop.files(), ["paper.safetensors"]);
    for request in shop.site.seen() {
        let is_download = request.path.starts_with("/api/download");
        assert_eq!(request.key.is_some(), is_download, "{}", request.path);
    }
    assert!(shop.storage.seen().iter().all(|request| request.key.is_none()));

    backend.send(download(&model));
    assert!(backend.notice().await.text.contains("already installed as \"Paper\""));
    state(&mut backend, installed).await;
    assert_eq!(shop.storage.seen().len(), 1);

    backend.send(Command::DeleteAddon { kind: AddonKind::Lora, file: addon.file });
    state(&mut backend, |state| *state == ModelState::Missing).await;
    backend.shutdown().await;
}

#[tokio::test]
async fn a_paused_download_continues_from_the_original_address_after_a_restart() {
    let shop = shop("paper.safetensors").await;
    shop.storage.on("/file", Answer::Stall(shop.content.clone(), 5000));
    let (mut backend, model) = shop.open().await;
    backend.send(download(&model));
    shop.partial(5000).await;
    backend.send(Command::PauseAddon(shop.source()));
    let paused = state(&mut backend, |state| matches!(state, ModelState::Paused { .. })).await;
    let total = shop.content.len() as u64;
    assert_eq!(paused, ModelState::Paused { done: 5000, total });
    backend.shutdown().await;

    // The first link has expired in the meantime.
    shop.storage.on("/file?signature=s1", Answer::Status(403));
    shop.storage.on("/file?signature=s2", Answer::File(shop.content.clone()));
    let renewed = Answer::Redirect(shop.storage.url("/file?signature=s2"));
    shop.site.on("/api/download/models/70", renewed);
    let (mut backend, model) = shop.open().await;
    backend.send(download(&model));
    state(&mut backend, installed).await;
    assert_eq!(shop.storage.seen()[1].range.as_deref(), Some("bytes=5000-"));
    assert_eq!(shop.files(), ["paper.safetensors"]);
    backend.shutdown().await;
}

#[tokio::test]
async fn a_cancelled_download_leaves_nothing() {
    let shop = shop("paper.safetensors").await;
    shop.storage.on("/file", Answer::Stall(shop.content.clone(), 5000));
    let (mut backend, model) = shop.open().await;
    backend.send(download(&model));
    shop.partial(5000).await;
    backend.send(Command::CancelAddon(shop.source()));
    state(&mut backend, |state| *state == ModelState::Missing).await;
    assert!(shop.files().is_empty());

    // Also after a restart, when only the file is left.
    backend.send(download(&model));
    shop.partial(5000).await;
    backend.shutdown().await;
    assert_eq!(shop.files().len(), 1);
    let mut backend = Backend::start(&shop.project);
    backend.send(Command::CancelAddon(shop.source()));
    state(&mut backend, |state| *state == ModelState::Missing).await;
    assert!(shop.files().is_empty());
    backend.shutdown().await;
}

#[tokio::test]
async fn wrong_content_is_deleted() {
    let shop = shop("paper.safetensors").await;
    let mut wrong = shop.content.clone();
    *wrong.last_mut().unwrap() ^= 1;
    shop.storage.on("/file", Answer::File(wrong));
    let (mut backend, model) = shop.open().await;
    backend.send(download(&model));
    assert!(failure(&mut backend).await.contains("damaged"));
    assert!(shop.files().is_empty());
    shop.storage.on("/file", Answer::File(shop.content.clone()));
    backend.send(download(&model));
    state(&mut backend, installed).await;
    backend.shutdown().await;
}

#[tokio::test]
async fn a_file_that_is_no_model_is_deleted_even_if_its_hash_is_right() {
    let mut shop = shop("paper.safetensors").await;
    shop.content = b"#!/bin/sh".to_vec();
    shop.site.search(&[shop.site.model(7, "Paper", &shop.content)], None);
    shop.storage.on("/file", Answer::File(shop.content.clone()));
    let (mut backend, model) = shop.open().await;
    backend.send(download(&model));
    assert!(failure(&mut backend).await.contains("not a usable model file"));
    assert!(shop.files().is_empty());
    backend.shutdown().await;
}

#[tokio::test]
async fn a_missing_or_refused_key_is_explained() {
    let shop = shop("paper.safetensors").await;
    let (mut backend, model) = shop.open().await;
    let path = "/api/download/models/70";
    for answer in [Answer::Status(401), Answer::Page, Answer::Status(403)] {
        shop.site.on(path, answer);
        backend.send(download(&model));
        let message = failure(&mut backend).await;
        assert!(message.contains("Add an API key") && message.contains(&shop.site.host));
    }
    let key = Some(Secret("secret".into()));
    backend.send(Command::SetHostKey { host: shop.site.host.clone(), key });
    backend.send(download(&model));
    let message = failure(&mut backend).await;
    assert!(message.contains("still valid") && !message.contains("secret"), "{message}");

    let mut paid = model.clone();
    paid.versions[0].paid = true;
    backend.send(Command::SetHostKey { host: shop.site.host.clone(), key: None });
    backend.send(download(&paid));
    assert!(failure(&mut backend).await.contains("must be bought"));
    let foreign = OnlineModel { host: "evil.example".into(), ..model };
    backend.send(download(&foreign));
    assert!(failure(&mut backend).await.contains("not in the list of hosts"));
    backend.shutdown().await;
}

#[tokio::test]
async fn an_insecure_redirect_is_refused() {
    let shop = shop("paper.safetensors").await;
    shop.site.on("/api/download", Answer::Redirect("http://example.org/file".into()));
    let (mut backend, model) = shop.open().await;
    backend.send(download(&model));
    assert!(failure(&mut backend).await.contains("insecure"));
    backend.shutdown().await;
}

#[tokio::test]
async fn a_file_name_cannot_leave_the_folder_or_replace_a_file() {
    let shop = shop("../../../taken.safetensors").await;
    let old = safetensors("zimage", &["a"], 3);
    shop.project.model_file("loras/taken.safetensors", &old);
    let (mut backend, model) = shop.open().await;
    backend.send(download(&model));
    backend.addon("taken-2.safetensors", |a| a.source.is_some()).await;
    assert_eq!(shop.files(), ["taken-2.safetensors", "taken.safetensors"]);
    assert_eq!(std::fs::read(shop.loras().join("taken.safetensors")).unwrap(), old);
    backend.shutdown().await;
}

/// A project with one open and one gated catalogue model, whose files are on `hub`.
fn catalogue(hub: &Site) -> (Project, Options) {
    let project =
        Project::with_models(&[("open", &[("o.bin", b"open")]), ("gated", &[("g.bin", b"gated")])]);
    let file = project.paths.catalog_file();
    let catalog = std::fs::read_to_string(&file).unwrap();
    std::fs::write(file, catalog.replace("id='gated'\n", "id='gated'\ngated=true\n")).unwrap();
    project.change_settings(|settings| use_hosts(settings, &[]));
    (project, Options { hub_url: hub.url(""), ..fast_options() })
}

#[tokio::test]
async fn the_hub_key_is_only_sent_for_gated_models_and_not_to_the_storage() {
    let (hub, storage) = (Site::start().await, Site::start().await);
    for (name, content) in [("o.bin", b"open".to_vec()), ("g.bin", b"gated".to_vec())] {
        let target = storage.url(&format!("/{name}"));
        // The hub first redirects within itself, for example after a repository was renamed.
        hub.on(&format!("/o/r/resolve/abc/{name}"), Answer::Redirect(format!("/moved/{name}")));
        hub.on(&format!("/moved/{name}"), Answer::Redirect(target));
        storage.on(&format!("/{name}"), Answer::File(content));
    }
    let (project, options) = catalogue(&hub);
    let mut backend = Backend::start_with(&project, options);
    let key = Some(Secret("hub-key".into()));
    backend.send(Command::SetHostKey { host: "huggingface.co".into(), key });
    for id in ["open", "gated"] {
        backend.send(Command::DownloadModel(id.into()));
        backend.model(id, installed).await;
    }
    let keys: Vec<_> = hub.seen().into_iter().map(|request| request.key).collect();
    let sent = Some("Bearer hub-key".to_owned());
    assert_eq!(keys, [None, None, sent.clone(), sent]);
    assert_eq!(storage.seen().len(), 2);
    assert!(storage.seen().iter().all(|request| request.key.is_none()));
    backend.shutdown().await;
}

#[tokio::test]
async fn a_gated_model_explains_how_to_get_access() {
    let hub = Site::start().await;
    let (project, options) = catalogue(&hub);
    let mut backend = Backend::start_with(&project, options);
    for (status, expected) in [
        (
            401,
            "This model needs a Hugging Face key. Accept the licence on its page, then save a key",
        ),
        (403, "Accept the licence on the model's page with the same account"),
    ] {
        hub.on("/", Answer::Status(status));
        backend.send(Command::DownloadModel("gated".into()));
        let failed = |state: &ModelState| matches!(state, ModelState::Failed { .. });
        let state = backend.model("gated", failed).await;
        assert!(format!("{state:?}").contains(expected), "{state:?}");
    }
    assert!(hub.seen().iter().all(|request| request.key.is_none()));
    backend.shutdown().await;
}
