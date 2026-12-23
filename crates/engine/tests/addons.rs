//! LoRAs and checkpoints on disk: finding, identifying, importing, changing and deleting them.

#[path = "support/harness.rs"]
#[allow(dead_code)]
mod harness;
#[path = "support/http.rs"]
#[allow(dead_code)]
mod http;
#[path = "support/site.rs"]
#[allow(dead_code)]
mod site;

use harness::{Backend, Project, safetensors, sha256};
use lp_core::api::{Command, Event, NoticeLevel};
use lp_core::{Addon, AddonKind, Family};
use serde_json::{Value, json};
use site::{Answer, PICTURE, Site, use_hosts};

const LORA: AddonKind = AddonKind::Lora;

fn project(sites: &[&Site]) -> Project {
    let project = Project::new();
    project.change_settings(|settings| use_hosts(settings, sites));
    project
}

fn hashed(addon: &Addon) -> bool {
    addon.sha256.is_some()
}

/// What Civitai knows about one file, with the picture that belongs to it.
fn know(site: &Site, content: &[u8]) {
    let mut version = site.version(70, "paper", content);
    version["modelId"] = 7.into();
    version["model"] = json!({"name": "Paper Houses", "type": "LORA", "nsfw": false});
    version["baseModel"] = "Pony".into();
    site.on(&format!("/api/v1/model-versions/by-hash/{}", sha256(content)), Answer::Json(version));
    let mut model = site.model(7, "Paper Houses", content);
    model["modelVersions"][0]["baseModel"] = "Pony".into();
    site.on("/api/v1/models/7", Answer::Json(model));
    site.on("/width=450/", Answer::File(PICTURE.to_vec()));
}

#[tokio::test]
async fn files_are_found_hashed_and_remembered() {
    let project = project(&[]);
    let content = safetensors("zimage", &["a"], 9);
    project.model_file("loras/sub/a.safetensors", &content);
    project.model_file("checkpoints/b.safetensors", &safetensors("sdxl", &["a"], 5));
    project.model_file("loras/broken.safetensors", b"nonsense");
    project.model_file("vae/c.safetensors", &content);
    let mut backend = Backend::start(&project);
    let snapshot = backend.snapshot().await;
    assert_eq!(snapshot.addons, []);
    let lora = backend.addon("sub/a.safetensors", hashed).await;
    assert_eq!((lora.name.as_str(), &lora.family), ("a", &Some(Family::ZImage)));
    assert_eq!((lora.size, lora.sha256), (content.len() as u64, Some(sha256(&content))));
    let checkpoint = backend.addon("b.safetensors", hashed).await;
    assert_eq!(checkpoint.kind, AddonKind::Checkpoint);
    let events = backend.shutdown().await;
    let broken = |e: &&Event| matches!(e, Event::Addon(addon) if addon.file.contains("broken"));
    assert_eq!(events.iter().filter(broken).count(), 0);

    let mut backend = Backend::start(&project);
    let known = backend.snapshot().await.addons;
    assert_eq!(known.len(), 2);
    assert!(known.iter().all(hashed));
    backend.shutdown().await;
}

#[tokio::test]
async fn a_rescan_notices_added_replaced_and_removed_files() {
    let project = project(&[]);
    project.model_file("loras/a.safetensors", &safetensors("zimage", &["a"], 9));
    let mut backend = Backend::start(&project);
    let mut first = backend.addon("a.safetensors", hashed).await;
    first.favourite = true;
    first.trigger_words = vec!["old".into()];
    backend.send(Command::UpdateAddon(first));

    project.model_file("loras/a.safetensors", &safetensors("sdxl", &["a"], 20));
    project.model_file("loras/b.safetensors", &safetensors("zimage", &["a"], 9));
    project.model_file("loras/half.safetensors", &safetensors("zimage", &["a"], 9)[..100]);
    backend.send(Command::RescanAddons);
    let replaced = backend.addon("a.safetensors", |a| a.family == Some(Family::Sdxl)).await;
    assert!(replaced.favourite && replaced.trigger_words.is_empty());
    backend.addon("b.safetensors", |_| true).await;
    let notice = backend.notice().await;
    assert!(notice.text.contains("half.safetensors"), "{}", notice.text);
    backend.addon("a.safetensors", hashed).await;

    std::fs::remove_file(project.paths.models().join("loras/a.safetensors")).unwrap();
    backend.send(Command::RescanAddons);
    backend.addon_removed("a.safetensors").await;
    backend.shutdown().await;
    let mut backend = Backend::start(&project);
    let known = backend.snapshot().await.addons;
    assert_eq!(known.iter().map(|a| a.file.as_str()).collect::<Vec<_>>(), ["b.safetensors"]);
    backend.shutdown().await;
}

#[tokio::test]
async fn only_catalogue_models_with_a_family_are_listed() {
    let base = safetensors("sdxl", &["a"], 9);
    let other = safetensors("sdxl", &["a"], 8);
    let project = Project::with_models(&[
        ("base", &[("checkpoints/base.safetensors", &base)]),
        ("pose", &[("checkpoints/pose.safetensors", &other)]),
    ]);
    project.change_settings(|settings| use_hosts(settings, &[]));
    let catalog = std::fs::read_to_string(project.paths.catalog_file()).unwrap();
    let catalog = catalog.replace("id='base'\n", "id='base'\nfamily='SDXL'\n");
    std::fs::write(project.paths.catalog_file(), catalog).unwrap();
    let file = project.model_file("checkpoints/base.safetensors", &base);
    project.model_file("checkpoints/pose.safetensors", &other);

    let mut backend = Backend::start(&project);
    let addon = backend.addon("base.safetensors", |_| true).await;
    assert!(addon.from_catalog);
    assert_eq!((addon.name.as_str(), addon.family), ("Name of base", Some(Family::Sdxl)));
    assert_eq!(addon.sha256, Some(sha256(&base)));
    let kind = AddonKind::Checkpoint;
    backend.send(Command::DeleteAddon { kind, file: "base.safetensors".into() });
    assert_eq!(backend.notice().await.level, NoticeLevel::Info);
    assert!(file.exists());
    // Deleting the model itself also removes it from the checkpoints.
    backend.send(Command::DeleteModel("base".into()));
    backend.addon_removed("base.safetensors").await;
    let events = backend.shutdown().await;
    assert!(!events.iter().any(|e| matches!(e, Event::Addon(a) if a.file == "pose.safetensors")));
}

#[tokio::test]
async fn a_file_is_identified_by_its_hash() {
    let (unaware, site) = (Site::start().await, Site::start().await);
    let content = safetensors("sdxl", &["a"], 9);
    know(&site, &content);
    let project = project(&[&unaware, &site]);
    project.model_file("loras/a.safetensors", &content);
    let mut backend = Backend::start(&project);
    let found = backend.addon("a.safetensors", |_| true).await;
    backend.send(Command::UpdateAddon(Addon { favourite: true, strength: 0.6, ..found }));
    backend.addon("a.safetensors", hashed).await;
    assert!(site.seen().is_empty(), "nothing is looked up without being asked");

    backend.send(Command::IdentifyAddon { kind: LORA, file: "a.safetensors".into() });
    let addon = backend.addon("a.safetensors", |a| a.source.is_some()).await;
    assert_eq!((addon.name.as_str(), addon.version.as_str()), ("Paper Houses", "v1"));
    assert_eq!((addon.family, addon.trigger_words), (Some(Family::Pony), vec!["trigger".into()]));
    assert_eq!((addon.tags, addon.sell_images), (vec!["test".into()], Some(true)));
    assert_eq!((addon.favourite, addon.strength), (true, 0.6));
    let source = addon.source.unwrap();
    assert_eq!((source.host.as_str(), source.model, source.version), (&*site.host, 7, 70));
    let preview = addon.preview.unwrap();
    assert!(preview.starts_with(project.paths.addon_previews()));
    assert_eq!(std::fs::read(&preview).unwrap(), PICTURE);
    assert_eq!(unaware.seen().len(), 1);
    assert_eq!(site.seen()[0].agent.as_deref(), Some("model-browser/1.0"));

    backend.send(Command::DeleteAddon { kind: LORA, file: "a.safetensors".into() });
    backend.addon_removed("a.safetensors").await;
    assert!(!preview.exists());
    assert!(!project.paths.models().join("loras/a.safetensors").exists());
    backend.shutdown().await;
}

#[tokio::test]
async fn unknown_files_and_failing_hosts_are_explained() {
    let site = Site::start().await;
    let project = project(&[&site]);
    project.model_file("loras/a.safetensors", &safetensors("zimage", &["a"], 9));
    let mut backend = Backend::start(&project);
    backend.addon("a.safetensors", hashed).await;
    let identify = || Command::IdentifyAddon { kind: LORA, file: "a.safetensors".into() };
    backend.send(identify());
    let notice = backend.notice().await;
    assert_eq!(notice.level, NoticeLevel::Info);
    assert!(notice.text.contains("No host knows"), "{}", notice.text);
    site.on("/", Answer::Status(500));
    backend.send(identify());
    assert_eq!(backend.notice().await.level, NoticeLevel::Warning);
    backend.shutdown().await;
}

#[tokio::test]
async fn an_import_copies_and_identifies_the_file() {
    let site = Site::start().await;
    let content = safetensors("sdxl", &["a"], 9);
    know(&site, &content);
    let project = project(&[&site]);
    let old = safetensors("zimage", &["a"], 7);
    project.model_file("loras/paper.safetensors", &old);
    let source = project.model_file("elsewhere/paper.safetensors", &content);
    let mut backend = Backend::start(&project);
    backend.addon("paper.safetensors", hashed).await;
    let import = || Command::ImportAddon { kind: LORA, source: source.clone() };
    backend.send(import());
    backend.addon("paper-2.safetensors", |a| a.name == "Paper Houses").await;
    let folder = project.paths.models().join("loras");
    assert_eq!(std::fs::read(folder.join("paper.safetensors")).unwrap(), old);
    assert_eq!(std::fs::read(folder.join("paper-2.safetensors")).unwrap(), content);
    assert!(source.exists());

    backend.send(import());
    assert!(backend.notice().await.text.contains("already installed as \"Paper Houses\""));
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 2, "no copy is left behind");
    backend.shutdown().await;
}

#[tokio::test]
async fn a_broken_file_is_not_imported() {
    let project = project(&[]);
    let good = safetensors("zimage", &["a"], 9);
    std::fs::create_dir_all(project.paths.models().join("loras")).unwrap();
    std::fs::write(project.paths.models().join("loras/.import-0"), "cut off").unwrap();
    let mut backend = Backend::start(&project);
    for (name, content) in [("cut.safetensors", &good[..good.len() - 1]), ("text.txt", b"hello")] {
        let source = project.model_file(&format!("elsewhere/{name}"), content);
        backend.send(Command::ImportAddon { kind: LORA, source });
        let notice = backend.notice().await;
        assert_eq!(notice.level, NoticeLevel::Error);
        assert!(notice.text.contains(name), "{}", notice.text);
    }
    let source = project.paths.models().join("missing.safetensors");
    backend.send(Command::ImportAddon { kind: LORA, source });
    backend.notice().await;
    assert_eq!(std::fs::read_dir(project.paths.models().join("loras")).unwrap().count(), 0);
    backend.shutdown().await;
}

#[tokio::test]
async fn only_the_fields_of_the_user_can_be_changed() {
    let project = project(&[]);
    project.model_file("loras/a.safetensors", &safetensors("zimage", &["a"], 9));
    let mut backend = Backend::start(&project);
    let known = backend.addon("a.safetensors", hashed).await;
    backend.send(Command::UpdateAddon(Addon {
        name: "  Mine ".into(),
        family: Some(Family::Sdxl),
        trigger_words: vec![" x ".into(), " ".into()],
        tags: vec!["t".into()],
        strength: f32::NAN,
        favourite: true,
        size: 1,
        sha256: None,
        preview: Some("/etc/passwd".into()),
        from_catalog: true,
        adult: true,
        ..known.clone()
    }));
    let changed = backend.addon("a.safetensors", |a| a.favourite).await;
    let expected = Addon {
        name: "Mine".into(),
        family: Some(Family::Sdxl),
        trigger_words: vec!["x".into()],
        tags: vec!["t".into()],
        favourite: true,
        ..known
    };
    assert_eq!(changed, expected);
    let unknown = Addon { file: "../../b.safetensors".into(), ..changed.clone() };
    backend.send(Command::UpdateAddon(unknown));
    backend.send(Command::DeleteAddon { kind: LORA, file: "../../b.safetensors".into() });
    backend.shutdown().await;
    let mut backend = Backend::start(&project);
    assert_eq!(backend.snapshot().await.addons, [changed]);
    backend.shutdown().await;
}

#[tokio::test]
async fn hashing_a_large_file_does_not_delay_the_shutdown() {
    let project = project(&[]);
    let size: u64 = 40 << 30;
    let header = json!({"a": {"dtype": "U8", "shape": [size], "data_offsets": [0, size]}});
    let header = Value::to_string(&header);
    let start = [&(header.len() as u64).to_le_bytes(), header.as_bytes()].concat();
    let path = project.model_file("checkpoints/big.safetensors", &start);
    // The file has a hole, so it needs no space.
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_len(start.len() as u64 + size).unwrap();
    let mut backend = Backend::start(&project);
    backend.addon("big.safetensors", |a| a.sha256.is_none()).await;
    let start = std::time::Instant::now();
    backend.shutdown().await;
    assert!(start.elapsed().as_secs() < 2);
}
