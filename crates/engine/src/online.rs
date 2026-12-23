//! Asks Civitai-compatible hosts for models and pictures.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use futures_util::future::join_all;
use lp_core::online::{OnlineCursor, OnlinePage, OnlineQuery, OnlineSort};
use lp_core::{AddonKind, AddonSource, Family, OnlineModel};
use reqwest::{StatusCode, Url};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::civitai::{self, Filter, LinkTarget, Page, Rejection};
use crate::files;
use crate::hosts::Host;
use crate::web::{Web, WebError};

const PAGE_SIZE: &str = "24";
/// A page of checkpoints with many versions has about 1.3 MB.
const MAX_ANSWER: usize = 10 << 20;
const MAX_PICTURE: usize = 10 << 20;

#[derive(Debug, PartialEq)]
enum ApiError {
    NotFound,
    /// A sentence for the user.
    Failed(String),
}

impl ApiError {
    fn sentence(self, missing: &str) -> String {
        match self {
            Self::NotFound => missing.to_owned(),
            Self::Failed(sentence) => sentence,
        }
    }
}

async fn ask(
    web: &Web,
    host: &Host,
    path: &str,
    parameters: &[(&str, &str)],
) -> Result<Value, ApiError> {
    let name = &host.name;
    let failed = |text: String| Err(ApiError::Failed(text));
    let Ok(url) = Url::parse_with_params(&host.url(path), parameters) else {
        return failed(format!("{name} is not a valid address."));
    };
    let (status, body) = match web.get_all(url.as_str(), host.key.as_ref(), MAX_ANSWER).await {
        Ok(answer) => answer,
        Err(WebError::Network(reason)) => {
            tracing::warn!("{name}: {reason}");
            return failed(format!(
                "{name} could not be reached. Check the internet connection and try again."
            ));
        }
        Err(WebError::Refused(reason)) => {
            return failed(format!("{name} could not be used: {reason}."));
        }
    };
    match status {
        StatusCode::NOT_FOUND => Err(ApiError::NotFound),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => failed(needs_key(host)),
        StatusCode::TOO_MANY_REQUESTS => {
            failed(format!("{name} got too many requests. Wait a minute and try again."))
        }
        status if !status.is_success() => {
            failed(format!("{name} has a problem at the moment ({status}). Try again later."))
        }
        _ => serde_json::from_slice(&body).or_else(|_| failed(unreadable(name))),
    }
}

/// What to do about a refused request.
pub fn needs_key(host: &Host) -> String {
    let name = &host.name;
    if host.key.is_some() {
        format!(
            "{name} refused the request. Check in Settings that its API key is still valid, and on \
             the website that you have access to this file."
        )
    } else {
        format!("{name} asks for an account. Add an API key for it in Settings and try again.")
    }
}

fn unreadable(host: &str) -> String {
    format!("{host} sent an answer that could not be understood. It may not work like Civitai.")
}

/// Succeeds if the host answers a tiny search like Civitai.
pub async fn check_host(web: &Web, host: &Host) -> Result<(), String> {
    let answer = ask(web, host, "/api/v1/models", &[("limit", "1")]).await;
    let answer = answer.map_err(|e| e.sentence(&unreadable(&host.name)))?;
    let filter = Filter { kind: None, families: &Family::USABLE, adult: false };
    let page = civitai::read_page(&answer, &filter, &host.name);
    page.map(|_| ()).ok_or_else(|| unreadable(&host.name))
}

/// Searches all `hosts` at the same time. Fails only if none of them answers.
pub async fn search(
    web: &Web,
    hosts: &[Host],
    query: &OnlineQuery,
    cursor: Option<&OnlineCursor>,
    adult: bool,
) -> Result<OnlinePage, String> {
    let hosts: Vec<(&Host, Option<&String>)> = hosts
        .iter()
        .map(|host| (host, cursor.and_then(|cursor| cursor.0.get(&host.name))))
        // A host without a place in the cursor has no more results.
        .filter(|(_, place)| cursor.is_none() || place.is_some())
        .collect();
    let requests = hosts.iter().map(|(host, place)| search_host(web, host, query, *place, adult));
    let answers = join_all(requests).await;
    let names = hosts.iter().map(|(host, _)| host.name.clone());
    merge(names.zip(answers).collect())
}

async fn search_host(
    web: &Web,
    host: &Host,
    query: &OnlineQuery,
    cursor: Option<&String>,
    adult: bool,
) -> Result<Page, String> {
    let kind = match query.kind {
        AddonKind::Lora => "LORA",
        AddonKind::Checkpoint => "Checkpoint",
    };
    let sort = match query.sort {
        OnlineSort::MostDownloaded => "Most Downloaded",
        OnlineSort::HighestRated => "Highest Rated",
        OnlineSort::Newest => "Newest",
    };
    let nsfw = if adult { "true" } else { "false" };
    let mut parameters =
        vec![("types", kind), ("sort", sort), ("limit", PAGE_SIZE), ("nsfw", nsfw)];
    for family in &query.families {
        match family {
            Family::Other(name) => parameters.push(("baseModels", name)),
            known => parameters.extend(known.names().iter().map(|name| ("baseModels", *name))),
        }
    }
    let text = query.text.trim();
    parameters.extend((!text.is_empty()).then_some(("query", text)));
    parameters.extend(cursor.map(|cursor| ("cursor", cursor.as_str())));

    let answer = ask(web, host, "/api/v1/models", &parameters).await;
    let answer = answer.map_err(|e| e.sentence(&unreadable(&host.name)))?;
    let filter = Filter { kind: Some(query.kind), families: &query.families, adult };
    civitai::read_page(&answer, &filter, &host.name).ok_or_else(|| unreadable(&host.name))
}

/// The first host wins when several offer the same file.
fn merge(answers: Vec<(String, Result<Page, String>)>) -> Result<OnlinePage, String> {
    let mut result = OnlinePage::default();
    let mut files = HashSet::new();
    let mut hidden = HashSet::new();
    let mut next = BTreeMap::new();
    let count = answers.len();
    for (host, answer) in answers {
        let page = match answer {
            Ok(page) => page,
            Err(problem) => {
                result.problems.push((host, problem));
                continue;
            }
        };
        for mut model in page.models {
            model.versions.retain(|version| !files.contains(&version.sha256));
            files.extend(model.versions.iter().map(|version| version.sha256.clone()));
            if !model.versions.is_empty() {
                result.models.push(model);
            }
        }
        hidden.extend(page.hidden);
        next.extend(page.next.map(|cursor| (host, cursor)));
    }
    if count > 0 && result.problems.len() == count {
        let problems: Vec<String> = result.problems.into_iter().map(|(_, text)| text).collect();
        return Err(problems.join(" "));
    }
    result.hidden = hidden.len() as u32;
    result.next = (!next.is_empty()).then_some(OnlineCursor(next));
    Ok(result)
}

/// Finds the model behind a link. The version in the link comes first.
pub async fn open_link(
    web: &Web,
    host: &Host,
    target: LinkTarget,
    adult: bool,
) -> Result<OnlinePage, String> {
    let name = &host.name;
    let missing = format!("{name} has no model with this link. It may have been deleted.");
    let (id, version) = match target {
        LinkTarget::Model { id, version } => (id, version),
        LinkTarget::Version(version) => {
            let path = format!("/api/v1/model-versions/{version}");
            let answer = ask(web, host, &path, &[]).await.map_err(|e| e.sentence(&missing))?;
            let id = answer["modelId"].as_u64().ok_or_else(|| unreadable(name))?;
            (id, Some(version))
        }
    };
    let answer = ask(web, host, &format!("/api/v1/models/{id}"), &[]).await;
    let answer = answer.map_err(|e| e.sentence(&missing))?;
    let filter = Filter { kind: None, families: &Family::USABLE, adult };
    let mut model =
        civitai::read_model(&answer, &filter, name).map_err(|reason| explain(reason, name))?;
    if let Some(version) = version {
        let Some(index) = model.versions.iter().position(|v| v.id == version) else {
            return Err("The version in this link has no file that this app can use. Open the \
                        link of the model itself to see its other versions."
                .into());
        };
        model.versions[..=index].rotate_right(1);
    }
    Ok(OnlinePage { models: vec![model], ..OnlinePage::default() })
}

fn explain(reason: Rejection, host: &str) -> String {
    match reason {
        Rejection::Damaged => unreadable(host),
        Rejection::Adult(_) => "This model is rated as adult content and therefore hidden. You \
                                can change that in Settings."
            .into(),
        Rejection::Forbidden(_) => "This model cannot be shown because of its rating.".into(),
        Rejection::WrongType(kind) => {
            format!("This link leads to something else ({kind}). Only LoRAs and checkpoints work.")
        }
        Rejection::NoUsableVersion(mut families) => {
            families.retain(|family| !family.is_empty());
            families.sort();
            families.dedup();
            if families.is_empty() {
                return "This model has no file that can be downloaded.".into();
            }
            format!(
                "This model has no file that this app can use. It is made for {}.",
                families.join(", ")
            )
        }
    }
}

/// What a host knows about an installed file.
#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub name: String,
    pub version: String,
    pub family: Family,
    pub trigger_words: Vec<String>,
    pub tags: Vec<String>,
    pub source: AddonSource,
    pub sell_images: Option<bool>,
    pub adult: bool,
    /// Address of a harmless picture.
    pub picture: Option<String>,
}

/// Looks for a file by its hash. None if no host knows it.
pub async fn identify(web: &Web, hosts: &[Host], sha256: &str) -> Result<Option<Details>, String> {
    let mut problem = None;
    for host in hosts {
        let path = format!("/api/v1/model-versions/by-hash/{sha256}");
        match ask(web, host, &path, &[]).await {
            Ok(version) => match read_details(&version, &host.name) {
                Some(details) => return Ok(Some(complete(web, host, details).await)),
                None => problem = Some(unreadable(&host.name)),
            },
            Err(ApiError::NotFound) => {}
            Err(ApiError::Failed(text)) => problem = Some(text),
        }
    }
    problem.map_or(Ok(None), Err)
}

fn read_details(version: &Value, host: &str) -> Option<Details> {
    let previews = civitai::read_previews(&version["images"], false);
    Some(Details {
        name: Some(civitai::line(&version["model"]["name"], 150)).filter(|n| !n.is_empty())?,
        version: civitai::line(&version["name"], 100),
        family: Family::from(civitai::line(&version["baseModel"], 40)),
        trigger_words: civitai::lines(&version["trainedWords"], 30, 300),
        tags: vec![],
        source: AddonSource {
            host: host.to_owned(),
            model: version["modelId"].as_u64()?,
            version: version["id"].as_u64()?,
        },
        sell_images: None,
        adult: civitai::is_adult(version),
        picture: previews.into_iter().next().map(|picture| picture.url),
    })
}

/// Tags and permissions are only part of the model itself. They are not essential.
async fn complete(web: &Web, host: &Host, details: Details) -> Details {
    let path = format!("/api/v1/models/{}", details.source.model);
    let filter = Filter { kind: None, families: &Family::USABLE, adult: true };
    let answer = ask(web, host, &path, &[]).await.ok();
    let model = answer.and_then(|a| civitai::read_model(&a, &filter, &host.name).ok());
    match model {
        None => details,
        Some(OnlineModel { tags, sell_images, adult, .. }) => {
            Details { tags, sell_images, adult: adult || details.adult, ..details }
        }
    }
}

/// Loads a small version of a picture, from `cache` if possible.
pub async fn load_picture(web: &Web, cache: &Path, url: &str) -> Option<Arc<[u8]>> {
    let url = civitai::small_picture(url);
    let file = cache.join(files::hex(&Sha256::digest(&url)));
    if let Ok(picture) = std::fs::read(&file) {
        return Some(picture.into());
    }
    let picture = fetch_picture(web, &url).await?;
    if let Err(e) = files::write(&file, &picture) {
        tracing::warn!("a picture could not be cached: {e}");
    }
    Some(picture.into())
}

/// None if this is not a picture.
pub async fn fetch_picture(web: &Web, url: &str) -> Option<Vec<u8>> {
    let (status, picture) = web
        .get_all(url, None, MAX_PICTURE)
        .await
        .inspect_err(|e| tracing::warn!("a picture could not be loaded: {e:?}"))
        .ok()?;
    let usable = status.is_success() && is_picture(&picture);
    if !usable {
        tracing::warn!("a picture could not be loaded: {status}");
    }
    usable.then_some(picture)
}

/// The formats that the app can show.
fn is_picture(content: &[u8]) -> bool {
    content.starts_with(b"\xff\xd8\xff")
        || content.starts_with(b"\x89PNG\r\n\x1a\n")
        || (content.starts_with(b"RIFF") && content.get(8..12) == Some(b"WEBP"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lp_core::OnlineVersion;

    fn model(host: &str, id: u64, files: &[&str]) -> OnlineModel {
        let version = |(index, file): (usize, &&str)| OnlineVersion {
            id: index as u64,
            name: String::new(),
            family: Family::ZImage,
            trigger_words: vec![],
            file_name: String::new(),
            size: 1,
            sha256: (*file).to_owned(),
            paid: false,
            previews: vec![],
        };
        OnlineModel {
            host: host.into(),
            id,
            kind: AddonKind::Lora,
            name: String::new(),
            creator: None,
            description: String::new(),
            tags: vec![],
            downloads: 0,
            adult: false,
            sell_images: None,
            versions: files.iter().enumerate().map(version).collect(),
        }
    }

    #[test]
    fn the_same_file_is_only_listed_for_the_first_host() {
        let first = Page {
            models: vec![model("a", 1, &["x", "y"])],
            hidden: vec![5, 6],
            next: Some("2".into()),
        };
        let second = Page {
            models: vec![model("b", 1, &["y", "x"]), model("b", 2, &["x", "z"])],
            hidden: vec![6, 7],
            next: None,
        };
        let page = merge(vec![("a".into(), Ok(first)), ("b".into(), Ok(second))]).unwrap();
        let found: Vec<_> =
            page.models.iter().map(|m| (m.host.as_str(), m.id, m.versions.len())).collect();
        assert_eq!(found, [("a", 1, 2), ("b", 2, 1)]);
        assert_eq!(page.hidden, 3);
        assert_eq!(page.next, Some(OnlineCursor([("a".into(), "2".into())].into())));
    }

    #[test]
    fn only_the_failure_of_all_hosts_is_an_error() {
        let failed = |host: &str| (host.to_owned(), Err(format!("{host} is down.")));
        let page = merge(vec![failed("a"), ("b".into(), Ok(Page::default()))]).unwrap();
        assert_eq!(page.problems, [("a".to_owned(), "a is down.".to_owned())]);
        assert_eq!(merge(vec![failed("a"), failed("b")]), Err("a is down. b is down.".into()));
    }
}
