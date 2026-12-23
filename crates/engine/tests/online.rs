//! Searching for models on Civitai-compatible hosts, and the settings and keys of the hosts.

#[path = "support/harness.rs"]
#[allow(dead_code)]
mod harness;
#[path = "support/http.rs"]
#[allow(dead_code)]
mod http;
#[path = "support/site.rs"]
#[allow(dead_code)]
mod site;

use std::os::unix::fs::PermissionsExt;

use harness::{Backend, Project};
use lp_core::api::{Command, Event};
use lp_core::online::{OnlinePage, OnlineQuery, OnlineSort};
use lp_core::{AddonKind, Family, HostSetting, Secret, Settings};
use serde_json::json;
use site::{Answer, PICTURE, Site, use_hosts};

const KEY: &str = "key-1234567890";

fn project(sites: &[&Site]) -> Project {
    let project = Project::new();
    project.change_settings(|settings| use_hosts(settings, sites));
    project
}

fn query(text: &str) -> OnlineQuery {
    OnlineQuery {
        kind: AddonKind::Lora,
        text: text.into(),
        families: vec![Family::ZImage],
        sort: OnlineSort::MostDownloaded,
        host: None,
    }
}

async fn answer(backend: &mut Backend, wanted: u64) -> Result<OnlinePage, String> {
    backend
        .wait(|e| match e {
            Event::Online { request, result } if *request == wanted => Some(result.clone()),
            _ => None,
        })
        .await
}

async fn search(backend: &mut Backend, query: OnlineQuery) -> Result<OnlinePage, String> {
    backend.send(Command::SearchOnline { request: 1, query, cursor: None });
    answer(backend, 1).await
}

async fn open(backend: &mut Backend, link: &str) -> Result<OnlinePage, String> {
    backend.send(Command::OpenLink { request: 2, link: link.into() });
    answer(backend, 2).await
}

fn names(page: &OnlinePage) -> Vec<&str> {
    page.models.iter().map(|model| model.name.as_str()).collect()
}

async fn picture(backend: &mut Backend, wanted: &str) -> Option<Vec<u8>> {
    backend.send(Command::LoadOnlineImage(wanted.into()));
    backend
        .wait(|e| match e {
            Event::OnlineImage { url, image } if url == wanted => {
                Some(image.as_ref().map(|image| image.to_vec()))
            }
            _ => None,
        })
        .await
}

#[tokio::test]
async fn a_search_sends_the_filters_and_hides_adult_models() {
    let site = Site::start().await;
    let mut rated = site.model(2, "rated", b"2");
    rated["nsfwLevel"] = 31.into();
    site.search(&[site.model(1, "paper", b"1"), rated], None);
    let project = project(&[&site]);
    let mut backend = Backend::start(&project);
    let page = search(&mut backend, query("paper & card")).await.unwrap();
    assert_eq!((names(&page), page.hidden, &page.next), (vec!["paper"], 1, &None));
    let request = site.seen().remove(0);
    assert!(
        request.path.ends_with(
            "?types=LORA&sort=Most+Downloaded&limit=24&nsfw=false&baseModels=Z-Image\
         &baseModels=ZImageTurbo&baseModels=ZImageBase&query=paper+%26+card"
        ),
        "{}",
        request.path
    );
    assert_eq!((request.agent.as_deref(), request.key), (Some("model-browser/1.0"), None));

    allow_adult(&mut backend).await;
    let page = search(&mut backend, query("")).await.unwrap();
    assert_eq!((names(&page), page.hidden), (vec!["paper", "rated"], 0));
    assert!(page.models[1].adult);
    let path = site.seen().remove(1).path;
    assert!(path.contains("nsfw=true") && !path.contains("query"), "{path}");
    backend.shutdown().await;
}

async fn allow_adult(backend: &mut Backend) {
    // Hosts that are not mentioned stay as they are, so none is switched on by accident.
    backend.send(Command::UpdateSettings(Settings {
        show_adult: true,
        hosts: vec![],
        ..Settings::default()
    }));
    backend.wait(|e| matches!(e, Event::Settings(s) if s.show_adult).then_some(())).await;
}

#[tokio::test]
async fn several_hosts_are_searched_and_merged_page_by_page() {
    let (first, second) = (Site::start().await, Site::start().await);
    first.search(&[first.model(1, "both", b"1")], Some("24"));
    second.search(&[second.model(1, "both", b"1"), second.model(2, "own", b"2")], None);
    let project = project(&[&first, &second]);
    let mut backend = Backend::start(&project);
    let page = search(&mut backend, query("")).await.unwrap();
    let found: Vec<_> = page.models.iter().map(|m| (m.host.as_str(), m.name.as_str())).collect();
    assert_eq!(found, [(&*first.host, "both"), (&*second.host, "own")]);

    first.search(&[first.model(3, "more", b"3")], None);
    let cursor = page.next;
    assert_eq!(cursor.as_ref().unwrap().0.len(), 1);
    backend.send(Command::SearchOnline { request: 5, query: query(""), cursor });
    let page = answer(&mut backend, 5).await.unwrap();
    assert_eq!((names(&page), &page.next), (vec!["more"], &None));
    assert!(first.seen()[1].path.ends_with("&cursor=24"));
    assert_eq!(second.seen().len(), 1, "it has no further page");

    let one = OnlineQuery { host: Some(second.host.clone()), ..query("") };
    assert_eq!(search(&mut backend, one).await.unwrap().models.len(), 2);
    assert_eq!(first.seen().len(), 2);
    backend.shutdown().await;
}

#[tokio::test]
async fn a_failing_host_does_not_spoil_the_others() {
    let (good, bad) = (Site::start().await, Site::start().await);
    good.search(&[good.model(1, "paper", b"1")], None);
    let project = project(&[&bad, &good]);
    let mut backend = Backend::start(&project);
    for (answer, expected) in [
        (Answer::Status(503), "Try again later"),
        (Answer::Status(429), "Wait a minute"),
        (Answer::Status(401), "Add an API key"),
        (Answer::Page, "could not be understood"),
        (Answer::Json(json!({"error": "no"})), "could not be understood"),
        (Answer::File(vec![b'['; 11 << 20]), "too long"),
        (Answer::Redirect("http://example.org/".into()), "insecure"),
        (Answer::Redirect("/api/v1/models?again".into()), "redirects too often"),
    ] {
        bad.on("/", answer);
        let page = search(&mut backend, query("")).await.unwrap();
        assert_eq!(names(&page), ["paper"]);
        assert_eq!(page.problems.len(), 1);
        let (host, text) = &page.problems[0];
        assert!(*host == bad.host && text.contains(expected), "{text}");
    }
    good.on("/", Answer::Status(500));
    let error = search(&mut backend, query("")).await.unwrap_err();
    assert!(error.contains(&good.host) && error.contains(&bad.host), "{error}");
    backend.shutdown().await;
}

#[tokio::test]
async fn a_newer_request_replaces_an_older_one() {
    let site = Site::start().await;
    site.on("/", Answer::Hang);
    let project = project(&[&site]);
    let mut backend = Backend::start(&project);
    backend.send(Command::SearchOnline { request: 7, query: query("old"), cursor: None });
    while site.seen().is_empty() {
        tokio::task::yield_now().await;
    }
    site.search(&[site.model(1, "paper", b"1")], None);
    backend.send(Command::SearchOnline { request: 8, query: query("new"), cursor: None });
    answer(&mut backend, 8).await.unwrap();
    let nothing = OnlineQuery { families: vec![], ..query("") };
    assert!(search(&mut backend, nothing).await.is_err());
    site.on("/", Answer::Hang);
    backend.send(Command::SearchOnline { request: 9, query: query("last"), cursor: None });
    let events = backend.shutdown().await;
    let answered = |e: &&Event| matches!(e, Event::Online { request: 7 | 9, .. });
    assert_eq!(events.iter().filter(answered).count(), 0);
}

#[tokio::test]
async fn links_open_the_model_with_the_linked_version_first() {
    let site = Site::start().await;
    let mut model = site.model(5, "paper", b"1");
    for (id, date) in [(51, "2026-03-01"), (52, "2026-02-01")] {
        let mut version = site.version(id, "paper", &[id as u8]);
        version["publishedAt"] = date.into();
        model["modelVersions"].as_array_mut().unwrap().push(version);
    }
    site.on("/api/v1/models/5", Answer::Json(model.clone()));
    site.on("/api/v1/model-versions/52", Answer::Json(json!({"id": 52, "modelId": 5})));
    let project = project(&[&site]);
    let mut backend = Backend::start(&project);
    let versions = |page: OnlinePage| -> Vec<u64> {
        page.models[0].versions.iter().map(|version| version.id).collect()
    };
    for (path, expected) in [
        ("/models/5", [51, 52, 50]),
        ("/models/5/some-name?modelVersionId=52", [52, 51, 50]),
        ("/api/download/models/52?type=Model", [52, 51, 50]),
    ] {
        let page = open(&mut backend, &site.url(path)).await.unwrap();
        assert_eq!(versions(page), expected, "{path}");
    }
    let error = open(&mut backend, &site.url("/models/5?modelVersionId=99")).await.unwrap_err();
    assert!(error.contains("The version in this link"), "{error}");
    let error = open(&mut backend, &site.url("/models/6")).await.unwrap_err();
    assert!(error.contains("no model with this link"), "{error}");
    let error = open(&mut backend, "https://example.org/models/5").await.unwrap_err();
    assert!(error.contains("Add example.org to the hosts"), "{error}");
    assert!(open(&mut backend, "paper").await.unwrap_err().contains("not a link"));

    model["modelVersions"] = json!([site.version(53, "x", b"1")]);
    model["modelVersions"][0]["baseModel"] = "Flux.1 D".into();
    site.on("/api/v1/models/5", Answer::Json(model.clone()));
    let error = open(&mut backend, &site.url("/models/5")).await.unwrap_err();
    assert!(error.contains("made for Flux.1 D"), "{error}");
    model["nsfw"] = true.into();
    site.on("/api/v1/models/5", Answer::Json(model));
    let error = open(&mut backend, &site.url("/models/5")).await.unwrap_err();
    assert!(error.contains("adult content"), "{error}");
    backend.shutdown().await;
}

#[tokio::test]
async fn only_pictures_from_results_are_loaded_and_then_cached() {
    let site = Site::start().await;
    site.search(&[site.model(1, "paper", b"1"), site.model(2, "card", b"2")], None);
    site.on("/width=450/10.jpeg", Answer::Redirect("/storage/10.jpg".into()));
    site.on("/storage/", Answer::File(PICTURE.to_vec()));
    site.on("/width=450/20.jpeg", Answer::Page);
    let project = project(&[&site]);
    let mut backend = Backend::start(&project);
    let foreign = site.url("/original=true/10.jpeg");
    assert_eq!(picture(&mut backend, &foreign).await, None);
    assert!(site.seen().is_empty(), "the address was not part of a result yet");

    let page = search(&mut backend, query("")).await.unwrap();
    let url = |index: usize| page.models[index].versions[0].previews[0].url.clone();
    assert_eq!(url(0), foreign);
    assert_eq!(picture(&mut backend, &url(0)).await.as_deref(), Some(PICTURE));
    let requests = site.seen().len();
    assert_eq!(picture(&mut backend, &url(0)).await.as_deref(), Some(PICTURE));
    assert_eq!(site.seen().len(), requests, "the second time it comes from the disk");
    assert_eq!(picture(&mut backend, &url(1)).await, None, "a web page is not a picture");
    backend.shutdown().await;
}

#[tokio::test]
async fn a_host_is_checked_before_it_is_added() {
    let (good, bad) = (Site::start().await, Site::start().await);
    good.search(&[good.model(1, "paper", b"1")], None);
    let project = project(&[]);
    let mut backend = Backend::start(&project);
    let checked = |e: &Event| match e {
        Event::HostChecked { host, result } => Some((host.clone(), result.clone())),
        _ => None,
    };
    let add = |host: String| Command::AddHost { host, key: Some(Secret(KEY.into())) };
    for host in [bad.host.clone(), "http://example.org".into(), "huggingface.co".into()] {
        backend.send(add(host.clone()));
        let (answered, result) = backend.wait(checked).await;
        assert!(answered == host && result.is_err());
    }
    assert!(!backend.seen.iter().any(|e| matches!(e, Event::Hosts(_) | Event::Settings(_))));

    backend.send(add(good.url("/models?page=2")));
    let hosts = backend.hosts().await;
    let added = hosts.iter().find(|host| host.host == good.host).unwrap();
    assert!(added.enabled && added.has_key && added.searchable && !added.built_in);
    assert_eq!(backend.wait(checked).await, (good.host.clone(), Ok(())));
    assert_eq!(good.seen()[0].key, Some(format!("Bearer {KEY}")));

    for host in ["civitai.com", "huggingface.co", &good.host] {
        backend.send(Command::RemoveHost(host.into()));
    }
    let names: Vec<String> = backend.hosts().await.into_iter().map(|host| host.host).collect();
    assert_eq!(names, ["civitai.com", "civitai.red", "huggingface.co"]);
    let keys = std::fs::read_to_string(project.paths.keys_file()).unwrap();
    assert_eq!(keys, "{}", "the key is deleted together with its host");
    backend.shutdown().await;
}

#[tokio::test]
async fn hosts_can_only_be_switched_in_the_settings() {
    let site = Site::start().await;
    let project = project(&[&site]);
    let mut backend = Backend::start(&project);
    let setting = |host: &str, enabled| HostSetting { host: host.into(), enabled };
    let hosts = vec![setting("evil.example", true), setting(&site.host, false)];
    backend.send(Command::UpdateSettings(Settings { hosts, ..Settings::default() }));
    let hosts = backend.hosts().await;
    let states: Vec<_> = hosts.iter().map(|h| (h.host.as_str(), h.enabled)).collect();
    assert_eq!(
        states,
        [
            (&*site.host, false),
            ("civitai.com", false),
            ("civitai.red", false),
            ("huggingface.co", true)
        ]
    );
    assert!(search(&mut backend, query("")).await.unwrap_err().contains("Switch on a host"));
    backend.shutdown().await;
}

#[tokio::test]
async fn keys_are_private_and_only_sent_to_their_own_host() {
    let (own, other) = (Site::start().await, Site::start().await);
    own.search(&[], None);
    other.search(&[], None);
    let project = project(&[&own, &other]);
    let mut backend = Backend::start(&project);
    let key = |host: &str, key: &str| Command::SetHostKey {
        host: host.into(),
        key: Some(Secret(key.into())),
    };
    backend.send(key(&own.host, &format!(" {KEY}\n")));
    let has_key = |hosts: Vec<lp_core::HostInfo>| -> Vec<bool> {
        hosts.iter().map(|host| host.has_key).collect()
    };
    assert_eq!(has_key(backend.hosts().await), [true, false, false, false, false]);
    search(&mut backend, query("")).await.unwrap();
    assert_eq!(own.seen()[0].key, Some(format!("Bearer {KEY}")));
    assert_eq!(other.seen()[0].key, None);
    // A redirect to another host does not take the key along.
    own.on("/", Answer::Redirect(other.url("/api/v1/models?moved")));
    search(&mut backend, query("")).await.unwrap();
    assert!(own.seen()[1].key.is_some());
    assert_eq!(other.seen().len(), 3);
    assert!(other.seen().iter().all(|request| request.key.is_none()));

    backend.send(key("civitai.red", "shared"));
    assert_eq!(has_key(backend.hosts().await), [true, false, true, true, false]);
    backend.send(key("huggingface.co", "hub"));
    assert_eq!(has_key(backend.hosts().await), [true, false, true, true, true]);
    backend.send(key("unknown.example", "x"));
    backend.notice().await;
    let mode = std::fs::metadata(project.paths.keys_file()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(project.paths.keys_file()).unwrap()).unwrap();
    assert_eq!(saved["huggingface.co"], "hub");

    backend.send(Command::SetHostKey { host: own.host.clone(), key: None });
    assert_eq!(has_key(backend.hosts().await), [false, false, true, true, true]);
    let events = backend.shutdown().await;
    assert!(!format!("{events:?}").contains(KEY));
    let database = std::fs::read(project.paths.database_file()).unwrap();
    assert!(!database.windows(KEY.len()).any(|part| part == KEY.as_bytes()));
}
