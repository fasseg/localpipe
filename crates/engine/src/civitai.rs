//! Understands the answers and links of Civitai. Nothing in an answer is trusted: a damaged item
//! is left out and a missing field gets a harmless default.

use lp_core::online::OnlineImage;
use lp_core::{AddonKind, Family, OnlineModel, OnlineVersion};
use reqwest::Url;
use serde_json::Value;

use crate::files::EXTENSION;
use crate::hosts::{host_of, is_local, parse_address};

/// Bits of `nsfwLevel`: 1 PG, 2 PG-13, 4 R, 8 X, 16 XXX. A model has the bits of all its pictures.
const HARMLESS: u64 = 1 | 2;
const ADULT: u64 = 8 | 16;
const ALL_LEVELS: u64 = 31;

const MAX_PREVIEWS: usize = 8;

/// Which models and versions to keep.
#[derive(Debug, Clone, Copy)]
pub struct Filter<'a> {
    pub kind: Option<AddonKind>,
    pub families: &'a [Family],
    /// Also keep adult content.
    pub adult: bool,
}

/// One host's part of a search result.
#[derive(Debug, Default, PartialEq)]
pub struct Page {
    pub models: Vec<OnlineModel>,
    /// Identifies the models that were left out because of their rating.
    pub hidden: Vec<u64>,
    pub next: Option<String>,
}

/// Why a model is not shown.
#[derive(Debug, PartialEq)]
pub enum Rejection {
    Damaged,
    /// Rated as adult content, which the settings exclude.
    Adult(u64),
    /// Adult content that also shows a real or a young person. Never shown.
    Forbidden(u64),
    WrongType(String),
    /// Holds the families of its versions.
    NoUsableVersion(Vec<String>),
}

/// None if this is not a search result at all.
pub fn read_page(answer: &Value, filter: &Filter<'_>, host: &str) -> Option<Page> {
    let items = answer["items"].as_array()?;
    let mut page = Page::default();
    for item in items {
        match read_model(item, filter, host) {
            Ok(model) => page.models.push(model),
            Err(Rejection::Adult(id) | Rejection::Forbidden(id)) => page.hidden.push(id),
            Err(reason) => tracing::debug!("a search result was left out: {reason:?}"),
        }
    }
    page.next = match &answer["metadata"]["nextCursor"] {
        Value::String(cursor) if !cursor.is_empty() => Some(cursor.clone()),
        Value::Number(cursor) => Some(cursor.to_string()),
        _ => None,
    };
    page.next = page.next.filter(|_| !items.is_empty());
    Some(page)
}

pub fn read_model(item: &Value, filter: &Filter<'_>, host: &str) -> Result<OnlineModel, Rejection> {
    let id = item["id"].as_u64().ok_or(Rejection::Damaged)?;
    let kind = item["type"].as_str().ok_or(Rejection::Damaged)?;
    let kind = read_kind(kind).ok_or_else(|| Rejection::WrongType(line(&item["type"], 40)))?;
    if filter.kind.is_some_and(|wanted| wanted != kind) {
        return Err(Rejection::WrongType(line(&item["type"], 40)));
    }
    let level = level(&item["nsfwLevel"]).unwrap_or(0);
    let marked = is_set(&item["nsfw"]);
    let person = is_set(&item["minor"]) || is_set(&item["poi"]);
    if person && (marked || level & !HARMLESS != 0) {
        return Err(Rejection::Forbidden(id));
    }
    let adult = marked || level & ADULT != 0;
    if adult && !filter.adult {
        return Err(Rejection::Adult(id));
    }

    let entries = item["modelVersions"].as_array().map_or(&[][..], Vec::as_slice);
    let usable =
        |family: &Family| filter.families.contains(family) && is_family_usable(kind, family);
    let mut versions: Vec<(String, OnlineVersion)> = entries
        .iter()
        .filter_map(|entry| Some((line(&entry["publishedAt"], 40), read_version(entry, filter)?)))
        .filter(|(_, version)| usable(&version.family))
        .collect();
    if versions.is_empty() {
        let families = entries.iter().map(|entry| line(&entry["baseModel"], 40)).collect();
        return Err(Rejection::NoUsableVersion(families));
    }
    // The dates are written so that they sort like text.
    versions.sort_by(|(a, va), (b, vb)| (b, vb.id).cmp(&(a, va.id)));
    Ok(OnlineModel {
        host: host.to_owned(),
        id,
        kind,
        name: non_empty(line(&item["name"], 150)).unwrap_or_else(|| format!("Model {id}")),
        creator: non_empty(line(&item["creator"]["username"], 60)),
        description: plain_text(item["description"].as_str().unwrap_or_default(), 600),
        tags: lines(&item["tags"], 30, 60),
        downloads: item["stats"]["downloadCount"].as_u64().unwrap_or(0),
        adult,
        sell_images: read_sell_images(&item["allowCommercialUse"]),
        versions: versions.into_iter().map(|(_, version)| version).collect(),
    })
}

/// None if the version cannot be downloaded or has no suitable file.
fn read_version(entry: &Value, filter: &Filter<'_>) -> Option<OnlineVersion> {
    let is = |key: &str, value: &str| entry[key].as_str().is_none_or(|text| text == value);
    if !is("status", "Published") || !is("usageControl", "Download") {
        return None;
    }
    let availability = entry["availability"].as_str().unwrap_or("Public");
    if availability == "Private" {
        return None;
    }
    // The download address delivers the primary file, so another one is only used without it.
    let files = entry["files"].as_array()?;
    let file = files
        .iter()
        .find(|file| file["primary"] == true)
        .or_else(|| files.iter().find(|file| is_model_file(file)))?;
    let sha256 = file["hashes"]["SHA256"].as_str()?.to_ascii_lowercase();
    let size = (file["sizeKB"].as_f64()? * 1024.0).round();
    let is_hash = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
    if !is_model_file(file) || !is_hash || !(1.0..1e13).contains(&size) {
        return None;
    }
    Some(OnlineVersion {
        id: entry["id"].as_u64()?,
        name: line(&entry["name"], 100),
        family: Family::from(line(&entry["baseModel"], 40)),
        trigger_words: lines(&entry["trainedWords"], 30, 300),
        file_name: line(&file["name"], 200),
        size: size as u64,
        sha256,
        paid: availability == "EarlyAccess" || is_set(&entry["paidAccess"]),
        previews: read_previews(&entry["images"], filter.adult),
    })
}

fn is_model_file(file: &Value) -> bool {
    let kind = file["type"].as_str().unwrap_or("Model");
    let name = file["name"].as_str().unwrap_or_default().to_ascii_lowercase();
    let format = file["metadata"]["format"].as_str();
    matches!(kind, "Model" | "Pruned Model")
        && format.map_or(name.ends_with(EXTENSION), |format| format == "SafeTensor")
}

/// Harmless pictures first. Others only with `adult`, and only if their rating is known.
pub fn read_previews(images: &Value, adult: bool) -> Vec<OnlineImage> {
    let mut previews: Vec<(bool, OnlineImage)> = images
        .as_array()
        .into_iter()
        .flatten()
        .filter(|image| image["type"].as_str().is_none_or(|kind| kind == "image"))
        .filter_map(|image| {
            let level = level(&image["nsfwLevel"]).filter(|level| *level != 0)?;
            let harmless = level & !HARMLESS == 0;
            let person = is_set(&image["minor"]) || is_set(&image["poi"]);
            if !harmless && (!adult || person) {
                return None;
            }
            let url = Url::parse(image["url"].as_str()?).ok()?;
            if url.scheme() != "https" && !is_local(&url) {
                return None;
            }
            let side = |key: &str| image[key].as_u64().and_then(|n| n.try_into().ok()).unwrap_or(0);
            let (width, height) = (side("width"), side("height"));
            Some((harmless, OnlineImage { url: url.into(), width, height }))
        })
        .collect();
    previews.sort_by_key(|(harmless, _)| !harmless);
    previews.into_iter().map(|(_, image)| image).take(MAX_PREVIEWS).collect()
}

fn read_kind(name: &str) -> Option<AddonKind> {
    match name {
        // LoCon and DoRA are variants of LoRA that the engine loads in the same way.
        "LORA" | "LoCon" | "DoRA" => Some(AddonKind::Lora),
        "Checkpoint" => Some(AddonKind::Checkpoint),
        _ => None,
    }
}

/// Checkpoints are only used by the SDXL workflows.
pub fn is_family_usable(kind: AddonKind, family: &Family) -> bool {
    match kind {
        AddonKind::Lora => Family::USABLE.contains(family),
        AddonKind::Checkpoint => family.is_sdxl(),
    }
}

/// A list of permissions, or a single one in older answers, where "Sell" includes the others.
fn read_sell_images(value: &Value) -> Option<bool> {
    let allows = |value: &Value| value.as_str().is_some_and(|v| matches!(v, "Image" | "Sell"));
    match value {
        Value::Array(list) => Some(list.iter().any(allows)),
        Value::String(_) => Some(allows(value)),
        _ => None,
    }
}

/// None if there is no rating. A rating that makes no sense counts as the highest one.
fn level(value: &Value) -> Option<u64> {
    match value {
        Value::Null => None,
        value => Some(value.as_u64().unwrap_or(ALL_LEVELS)),
    }
}

fn is_set(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
}

pub fn is_adult(version: &Value) -> bool {
    is_set(&version["model"]["nsfw"])
        || level(&version["nsfwLevel"]).is_some_and(|level| level & ADULT != 0)
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

/// Text on one line without control characters. Anything else than text becomes empty.
pub fn line(value: &Value, limit: usize) -> String {
    let text = value.as_str().unwrap_or_default();
    let words = text.split(|c: char| c.is_whitespace() || is_invisible(c));
    shorten(&words.filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" "), limit)
}

pub fn lines(value: &Value, count: usize, limit: usize) -> Vec<String> {
    let texts = value.as_array().into_iter().flatten();
    texts.map(|text| line(text, limit)).filter(|text| !text.is_empty()).take(count).collect()
}

/// Control characters, and those that change the direction of the text around them.
fn is_invisible(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200b}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn shorten(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        None => text.to_owned(),
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
    }
}

/// Removes HTML tags and resolves the common entities.
fn plain_text(html: &str, limit: usize) -> String {
    // Descriptions can be very long, and only their start is shown.
    let html: String = html.chars().take(limit * 20).collect();
    let mut text = String::new();
    let mut rest = html.as_str();
    while let Some(start) = rest.find('<') {
        text += &rest[..start];
        let Some(length) = rest[start..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[start + 1..start + length].trim_start_matches('/').to_ascii_lowercase();
        if !["b", "i", "em", "strong", "span", "a", "u", "code"]
            .contains(&tag.split_whitespace().next().unwrap_or_default())
        {
            text.push(' ');
        }
        rest = &rest[start + length + 1..];
    }
    text += rest;
    for (entity, character) in [
        ("&nbsp;", " "),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ] {
        text = text.replace(entity, character);
    }
    line(&Value::String(text), limit)
}

/// What a pasted link leads to.
#[derive(Debug, PartialEq)]
pub struct Link {
    pub host: String,
    pub target: LinkTarget,
}

#[derive(Debug, PartialEq)]
pub enum LinkTarget {
    Model { id: u64, version: Option<u64> },
    Version(u64),
}

pub fn read_link(link: &str) -> Option<Link> {
    let url = parse_address(link.trim())?;
    let host = host_of(&url)?;
    let parts: Vec<&str> = url.path_segments()?.collect();
    let version = url.query_pairs().find(|(name, _)| name == "modelVersionId");
    let version = version.and_then(|(_, id)| id.parse().ok());
    let target = match parts[..] {
        ["models", id, ..] => LinkTarget::Model { id: id.parse().ok()?, version },
        ["api", "download", "models", version, ..] => LinkTarget::Version(version.parse().ok()?),
        _ => return None,
    };
    Some(Link { host, target })
}

/// The address of a small version of a picture. Others have no size in their address.
pub fn small_picture(url: &str) -> String {
    url.replacen("/original=true/", "/width=450/", 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ALL: Filter<'_> = Filter { kind: None, families: &Family::USABLE, adult: false };
    const WITH_ADULT: Filter<'_> = Filter { adult: true, ..ALL };

    fn item() -> Value {
        json!({
            "id": 7, "name": "Paper  Houses\n", "type": "LORA", "nsfw": false, "nsfwLevel": 1,
            "description": "<p>Folds <b>paper</b> &amp; card.</p><script>",
            "allowCommercialUse": ["Image", "Rent"], "creator": {"username": "maker"},
            "stats": {"downloadCount": 12}, "tags": ["paper", 5, ""],
            "modelVersions": [{
                "id": 70, "name": "v1", "baseModel": "ZImageTurbo", "availability": "Public",
                "publishedAt": "2026-01-01T00:00:00.000Z", "trainedWords": ["paperhouse"],
                "paidAccess": null,
                "files": [{
                    "name": "paper.safetensors", "sizeKB": 1.5, "type": "Model", "primary": true,
                    "metadata": {"format": "SafeTensor"}, "hashes": {"SHA256": "AB".repeat(32)}
                }],
                "images": [{"url": "https://pictures.example/original=true/1.jpeg",
                    "nsfwLevel": 1, "width": 100, "height": 200, "type": "image"}]
            }]
        })
    }

    fn changed(change: impl FnOnce(&mut Value)) -> Value {
        let mut item = item();
        change(&mut item);
        item
    }

    fn read(item: &Value) -> Result<OnlineModel, Rejection> {
        read_model(item, &ALL, "example.org")
    }

    #[test]
    fn a_complete_model_is_read() {
        let model = read(&item()).unwrap();
        assert_eq!((model.name.as_str(), model.kind), ("Paper Houses", AddonKind::Lora));
        assert_eq!(model.description, "Folds paper & card.");
        assert_eq!((model.creator.as_deref(), model.downloads), (Some("maker"), 12));
        assert_eq!((model.tags, model.sell_images), (vec!["paper".to_owned()], Some(true)));
        let version = &model.versions[0];
        assert_eq!((version.size, version.sha256.as_str()), (1536, "ab".repeat(32).as_str()));
        assert_eq!((&version.family, version.paid), (&Family::ZImage, false));
        assert_eq!(version.previews[0].height, 200);
    }

    #[test]
    fn missing_and_odd_fields_get_defaults() {
        let bare = json!({"id": 1, "type": "LORA", "name": 5, "stats": [], "tags": "x",
        "modelVersions": [{"id": 2, "baseModel": "Pony", "files": [{
            "name": "a.safetensors", "sizeKB": 1, "hashes": {"SHA256": "0".repeat(64)}}]}]});
        let model = read(&bare).unwrap();
        assert_eq!(
            (model.name.as_str(), model.creator, model.sell_images),
            ("Model 1", None, None)
        );
        assert!(
            model.versions[0].previews.is_empty() && model.versions[0].trigger_words.is_empty()
        );
        let older = changed(|item| item["allowCommercialUse"] = "Sell".into());
        assert_eq!(read(&older).unwrap().sell_images, Some(true));
        let none = changed(|item| item["allowCommercialUse"] = json!(["RentCivit"]));
        assert_eq!(read(&none).unwrap().sell_images, Some(false));
    }

    #[test]
    fn a_damaged_item_does_not_lose_the_page() {
        let answer = json!({"items": [null, 5, {"id": "x"}, {"id": 3}, item()],
            "metadata": {"nextCursor": 24}});
        let page = read_page(&answer, &ALL, "example.org").unwrap();
        assert_eq!((page.models.len(), page.next.as_deref()), (1, Some("24")));
        let last = json!({"items": [item()]});
        assert_eq!(read_page(&last, &ALL, "example.org").unwrap().next, None);
        let empty = json!({"items": [], "metadata": {"nextCursor": "24"}});
        assert_eq!(read_page(&empty, &ALL, "example.org").unwrap(), Page::default());
        assert_eq!(read_page(&json!({"error": "x"}), &ALL, "example.org"), None);
    }

    #[test]
    fn only_versions_with_a_usable_file_are_kept() {
        for (path, value) in [
            ("/modelVersions/0/baseModel", json!("Flux.1 D")),
            ("/modelVersions/0/availability", json!("Private")),
            ("/modelVersions/0/files", json!([])),
            ("/modelVersions/0/files/0/hashes", json!({})),
            ("/modelVersions/0/files/0/hashes/SHA256", json!("abc")),
            ("/modelVersions/0/files/0/metadata/format", json!("PickleTensor")),
            ("/modelVersions/0/files/0/type", json!("VAE")),
            ("/modelVersions/0/files/0/sizeKB", json!(-1)),
        ] {
            let item = changed(|item| *item.pointer_mut(path).unwrap() = value);
            assert!(matches!(read(&item), Err(Rejection::NoUsableVersion(_))), "{path}");
        }
        let locked = changed(|i| i["modelVersions"][0]["usageControl"] = "Generation".into());
        assert!(read(&locked).is_err());
        // The download would deliver the primary file, not the second one.
        let other = changed(|item| {
            let files = item["modelVersions"][0]["files"].as_array_mut().unwrap();
            files.insert(0, json!({"primary": true, "name": "a.gguf"}));
            files[1]["primary"] = false.into();
        });
        assert!(read(&other).is_err());
        let wrong = changed(|item| item["type"] = "Embedding".into());
        assert_eq!(read(&wrong), Err(Rejection::WrongType("Embedding".into())));
        let checkpoint = changed(|item| item["type"] = "Checkpoint".into());
        assert!(read(&checkpoint).is_err(), "only SDXL checkpoints can be used");
    }

    #[test]
    fn the_newest_version_comes_first_and_paid_ones_are_marked() {
        let item = changed(|item| {
            let mut newer = item["modelVersions"][0].clone();
            newer["id"] = 60.into();
            newer["publishedAt"] = "2026-02-01T00:00:00.000Z".into();
            newer["paidAccess"] = json!({"permanent": true, "endsAt": null});
            item["modelVersions"].as_array_mut().unwrap().push(newer);
        });
        let versions = read(&item).unwrap().versions;
        assert_eq!(
            versions.iter().map(|v| (v.id, v.paid)).collect::<Vec<_>>(),
            [(60, true), (70, false)]
        );
    }

    #[test]
    fn models_with_an_adult_rating_are_hidden_unless_wanted() {
        for (nsfw, level, hidden) in [
            (json!(false), json!(7), false),
            (json!(false), json!(9), true),
            (json!(false), json!(31), true),
            (json!(true), json!(1), true),
            (json!("yes"), json!(1), true),
            (json!(false), json!("high"), true),
            (json!(null), json!(null), false),
        ] {
            let item = changed(|item| {
                item["nsfw"] = nsfw;
                item["nsfwLevel"] = level;
            });
            assert_eq!(read(&item) == Err(Rejection::Adult(7)), hidden, "{item}");
            assert_eq!(read_model(&item, &WITH_ADULT, "x").unwrap().adult, hidden);
        }
    }

    #[test]
    fn real_and_young_people_with_an_adult_rating_are_never_shown() {
        for key in ["minor", "poi"] {
            for level in [4, 8, 16] {
                let item = changed(|item| {
                    item[key] = true.into();
                    item["nsfwLevel"] = (level | 1).into();
                });
                let result = read_model(&item, &WITH_ADULT, "x");
                assert_eq!(result, Err(Rejection::Forbidden(7)), "{key} {level}");
            }
            assert!(read(&changed(|item| item[key] = true.into())).is_ok());
        }
    }

    #[test]
    fn preview_pictures_are_filtered_one_by_one() {
        let picture = |name: &str, level: Value| json!({"url": format!("https://x.example/{name}"), "nsfwLevel": level, "type": "image"});
        let mut video = picture("video", json!(1));
        video["type"] = "video".into();
        let mut person = picture("person", json!(8));
        person["poi"] = true.into();
        let mut insecure = picture("insecure", json!(1));
        insecure["url"] = "http://x.example/insecure".into();
        let images = json!([
            picture("r", json!(4)),
            picture("x", json!(8)),
            picture("unrated", json!(null)),
            picture("zero", json!(0)),
            video,
            person,
            insecure,
            picture("pg", json!(1)),
            picture("pg13", json!(2)),
        ]);
        let names = |adult| -> Vec<String> {
            let previews = read_previews(&images, adult);
            previews.iter().map(|p| p.url.rsplit('/').next().unwrap().to_owned()).collect()
        };
        assert_eq!(names(false), ["pg", "pg13"]);
        assert_eq!(names(true), ["pg", "pg13", "r", "x"]);
    }

    #[test]
    fn links_are_understood() {
        let model = |id, version| LinkTarget::Model { id, version };
        for (link, host, target) in [
            ("https://civitai.com/models/12", "civitai.com", model(12, None)),
            (" civitai.com/models/12/some-name ", "civitai.com", model(12, None)),
            (
                "https://www.civitai.com/models/12/a?modelVersionId=34&x=1#top",
                "civitai.com",
                model(12, Some(34)),
            ),
            ("https://civitai.green/models/12", "civitai.com", model(12, None)),
            ("https://civitai.red/models/12", "civitai.red", model(12, None)),
            (
                "https://civitai.com/api/download/models/34?type=Model",
                "civitai.com",
                LinkTarget::Version(34),
            ),
            ("https://example.org:81/models/12", "example.org:81", model(12, None)),
        ] {
            assert_eq!(read_link(link), Some(Link { host: host.into(), target }), "{link}");
        }
        for link in [
            "",
            "hello",
            "https://civitai.com",
            "https://civitai.com/models/abc",
            "https://civitai.com/user/x",
            "javascript:alert(1)",
        ] {
            assert_eq!(read_link(link), None, "{link}");
        }
    }

    #[test]
    fn texts_are_cleaned_and_shortened() {
        assert_eq!(line(&json!(" a\u{202e}b\0\tc "), 10), "a b c");
        assert_eq!(line(&json!("ääää"), 3), "äää…");
        assert_eq!(plain_text("<h1>One</h1>Two &lt;b&gt; <a href='x'>3</a>", 50), "One Two <b> 3");
        assert_eq!(plain_text("cut <off", 50), "cut");
    }
}
