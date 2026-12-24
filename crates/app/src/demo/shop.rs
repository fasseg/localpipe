//! Add-ons, their downloads and an invented site to search, for the demo.

use std::path::PathBuf;

use image::ImageFormat;
use lp_core::api::{Command, Event, ModelState, Notice, NoticeLevel};
use lp_core::online::{
    CATALOG_HOST, OnlineCursor, OnlineImage, OnlinePage, OnlineQuery, OnlineSort, OnlineVersion,
};
use lp_core::{
    Addon, AddonKind, AddonSource, Family, HostInfo, OnlineModel, ProjectPaths, Settings,
};
use tokio::sync::mpsc::UnboundedSender;

use super::art::{encode, scene};

const SITE: &str = "civitai.com";
/// Ticks until an answer arrives.
const ANSWER: u32 = 7;
const PAGE: usize = 14;
/// Ticks that a download takes.
const DOWNLOAD: u64 = 40;

const LOOKS: [&str; 10] = [
    "Watercolour",
    "Misty",
    "Pixel",
    "Clay",
    "Ink wash",
    "Low poly",
    "Golden hour",
    "Paper cut",
    "Charcoal",
    "Isometric",
];
const THINGS: [&str; 6] = ["Landscapes", "Props", "Interiors", "Forests", "Castles", "Machines"];
const PEOPLE: [&str; 5] = ["northwind", "papermill", "quietpixel", "lanternworks", "owlbyte"];

pub struct Shop {
    previews: PathBuf,
    events: UnboundedSender<Event>,
    pub addons: Vec<Addon>,
    pub hosts: Vec<HostInfo>,
    show_adult: bool,
    downloads: Vec<Download>,
    /// Answers and the ticks until they are sent. Only the newest search is answered.
    later: Vec<(u32, Event)>,
}

struct Download {
    model: OnlineModel,
    version: OnlineVersion,
    done: u64,
    active: bool,
}

fn addon(kind: AddonKind, file: &str, name: &str, family: Option<Family>, size: u64) -> Addon {
    Addon {
        kind,
        file: file.into(),
        name: name.into(),
        version: "1.0".into(),
        family,
        size,
        sha256: Some(format!("{:064x}", hash(file))),
        trigger_words: Vec::new(),
        tags: Vec::new(),
        preview: None,
        source: None,
        sell_images: None,
        favourite: false,
        strength: 1.0,
        adult: false,
        from_catalog: false,
    }
}

fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Add-ons that are installed when the demo starts.
pub fn installed() -> Vec<Addon> {
    use AddonKind::{Checkpoint, Lora};
    let words = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
    vec![
        Addon {
            trigger_words: words(&["watercolour wash", "soft paper texture", "loose brushwork"]),
            strength: 0.8,
            favourite: true,
            sell_images: Some(true),
            ..addon(
                Lora,
                "watercolour-landscapes.safetensors",
                "Watercolour Landscapes",
                Some(Family::ZImage),
                170_100_000,
            )
        },
        Addon {
            trigger_words: words(&["low poly"]),
            sell_images: Some(false),
            ..addon(
                Lora,
                "low-poly-props.safetensors",
                "Low Poly Props",
                Some(Family::ZImage),
                85_300_000,
            )
        },
        addon(
            Lora,
            "clay-figures.safetensors",
            "Clay Figures",
            Some(Family::QwenImage2),
            295_000_000,
        ),
        Addon {
            trigger_words: words(&["ink wash style"]),
            ..addon(Lora, "ink-wash.safetensors", "Ink Wash", Some(Family::Pony), 228_000_000)
        },
        addon(Lora, "my_training_run_03.safetensors", "my_training_run_03", None, 156_000_000),
        Addon {
            sell_images: Some(true),
            ..addon(
                Checkpoint,
                "meadow-realistic.safetensors",
                "Meadow Realistic",
                Some(Family::Illustrious),
                6_940_000_000,
            )
        },
    ]
}

pub fn hosts() -> Vec<HostInfo> {
    let host = |host: &str, enabled, searchable| HostInfo {
        host: host.into(),
        enabled,
        built_in: true,
        has_key: false,
        searchable,
    };
    vec![host(SITE, true, true), host("civitai.red", false, true), host(CATALOG_HOST, true, false)]
}

/// An invented model. The same index always gives the same one.
pub fn invented(index: usize, kind: AddonKind, family: &Family) -> OnlineModel {
    let look = LOOKS[index % LOOKS.len()];
    let thing = THINGS[(index / LOOKS.len() + index) % THINGS.len()];
    let kind_id = if kind == AddonKind::Lora { 1 } else { 2 };
    let id = 41_000 + kind_id * 10_000 + index as u64 * 37 + hash(family.name()) % 1_000;
    let name = match kind {
        AddonKind::Lora => format!("{look} {thing}"),
        AddonKind::Checkpoint => format!("{look} Realism XL"),
    };
    let version = |number: u64| {
        let size = match kind {
            AddonKind::Lora => 90_000_000 + (id * 7_919) % 260_000_000,
            AddonKind::Checkpoint => 6_500_000_000 + (id * 7_919) % 400_000_000,
        };
        OnlineVersion {
            id: id * 10 + number,
            name: format!("v{number}.0"),
            family: family.clone(),
            trigger_words: vec![look.to_lowercase(), format!("{} scene", look.to_lowercase())],
            file_name: format!("{}_{number}.safetensors", name.to_lowercase().replace(' ', "_")),
            size,
            sha256: format!("{:064x}", hash(&format!("{id}-{number}"))),
            paid: index % 11 == 6,
            previews: vec![OnlineImage {
                url: format!("https://images.example.org/{id}-{number}.jpg"),
                width: 448,
                height: 576,
            }],
        }
    };
    OnlineModel {
        host: SITE.into(),
        id,
        kind,
        creator: Some(PEOPLE[index % PEOPLE.len()].into()),
        description: format!(
            "Gives pictures a {} look. Works best at a strength between 0.6 and 0.9. Trained on \
             140 pictures that I painted myself.",
            look.to_lowercase()
        ),
        name: name.clone(),
        tags: vec!["style".into()],
        downloads: 184_000 / (index as u64 + 1) + 87,
        adult: index % 5 == 3,
        sell_images: [Some(true), None, Some(false)][index % 3],
        versions: (1..=1 + index as u64 % 3).rev().map(version).collect(),
    }
}

impl Shop {
    pub fn new(paths: &ProjectPaths, events: UnboundedSender<Event>) -> Self {
        let mut shop = Self {
            previews: paths.addon_previews(),
            events,
            addons: Vec::new(),
            hosts: hosts(),
            show_adult: false,
            downloads: Vec::new(),
            later: Vec::new(),
        };
        shop.addons = installed();
        let files: Vec<String> = shop.addons.iter().map(|addon| addon.file.clone()).collect();
        for (index, file) in files.iter().enumerate() {
            // Not every file has a picture.
            if shop.addons[index].family.is_some() {
                shop.addons[index].preview = shop.draw_preview(file);
            }
        }
        shop
    }

    fn draw_preview(&self, file: &str) -> Option<PathBuf> {
        let path = self.previews.join(format!("{:x}.jpg", hash(file)));
        let image = encode(&scene(hash(file) as u32, 448, 576, 0.0), ImageFormat::Jpeg).ok()?;
        std::fs::create_dir_all(&self.previews).ok()?;
        std::fs::write(&path, image).ok()?;
        Some(path)
    }

    fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    pub fn notice(&self, level: NoticeLevel, text: &str) {
        self.send(Event::Notice(Notice { level, text: text.into() }));
    }

    pub fn has_key(&self, host: &str) -> bool {
        self.hosts.iter().any(|known| known.host == host && known.has_key)
    }

    pub fn apply(&mut self, settings: &Settings) {
        self.show_adult = settings.show_adult;
        for setting in &settings.hosts {
            if let Some(host) = self.hosts.iter_mut().find(|host| host.host == setting.host) {
                host.enabled = setting.enabled;
            }
        }
    }

    pub fn handle(&mut self, command: Command) {
        match command {
            Command::SearchOnline { request, query, cursor } => {
                let result = Ok(self.search(&query, cursor.as_ref()));
                self.answer(Event::Online { request, result });
            }
            Command::OpenLink { request, link } => {
                let result = if link.starts_with("https://") {
                    let models = vec![invented(2, AddonKind::Lora, &Family::ZImage)];
                    Ok(OnlinePage { models, ..Default::default() })
                } else {
                    Err("This is not a link to a model. Copy it from the address bar.".into())
                };
                self.answer(Event::Online { request, result });
            }
            Command::LoadOnlineImage(url) => {
                let image = encode(&scene(hash(&url) as u32, 448, 576, 0.0), ImageFormat::Jpeg);
                let image = image.ok().map(Into::into);
                self.later.push((3, Event::OnlineImage { url, image }));
            }
            Command::DownloadAddon { model, version } => self.download(*model, version),
            Command::PauseAddon(source) => {
                if let Some(download) = self.find(&source) {
                    download.active = false;
                    let state =
                        ModelState::Paused { done: download.done, total: download.version.size };
                    self.send(Event::AddonDownload { source, state });
                }
            }
            Command::CancelAddon(source) => {
                self.downloads.retain(|download| download.source() != source);
                self.send(Event::AddonDownload { source, state: ModelState::Missing });
            }
            Command::UpdateAddon(addon) => self.put(addon),
            Command::DeleteAddon { kind, file } => {
                self.addons.retain(|addon| addon.kind != kind || addon.file != file);
                self.send(Event::AddonRemoved { kind, file });
            }
            Command::IdentifyAddon { kind, file } => {
                let known = self.addons.iter().find(|a| a.kind == kind && a.file == file);
                let Some(addon) = known.cloned() else { return };
                let addon = Addon {
                    family: addon.family.or(Some(Family::ZImage)),
                    source: Some(AddonSource { host: SITE.into(), model: 41_007, version: 1 }),
                    ..addon
                };
                self.addons.retain(|a| a.kind != kind || a.file != file);
                self.addons.push(addon.clone());
                let text = format!("{} was found on {SITE}.", addon.name);
                self.later.push((ANSWER, Event::Addon(addon)));
                let notice = Notice { level: NoticeLevel::Info, text };
                self.later.push((ANSWER, Event::Notice(notice)));
            }
            Command::ImportAddon { kind, source } => {
                let file = source.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let name = file.trim_end_matches(".safetensors").to_owned();
                let mut new = addon(kind, &file, &name, None, 144_000_000);
                new.preview = self.draw_preview(&file);
                self.addons.push(new.clone());
                self.later.push((25, Event::Addon(new)));
            }
            Command::RescanAddons => {
                self.notice(NoticeLevel::Info, "No new files were found.");
            }
            Command::AddHost { host, key } => {
                let result = if host.ends_with(".org") {
                    Ok(())
                } else {
                    Err(format!("{host} does not answer like Civitai, so it cannot be used here."))
                };
                if result.is_ok() && !self.hosts.iter().any(|known| known.host == host) {
                    let new = HostInfo {
                        host: host.clone(),
                        enabled: true,
                        built_in: false,
                        has_key: key.is_some(),
                        searchable: true,
                    };
                    self.hosts.insert(self.hosts.len() - 1, new);
                    self.later.push((ANSWER, Event::Hosts(self.hosts.clone())));
                }
                self.later.push((ANSWER, Event::HostChecked { host, result }));
            }
            Command::RemoveHost(host) => {
                self.hosts.retain(|known| known.host != host);
                self.send(Event::Hosts(self.hosts.clone()));
            }
            Command::SetHostKey { host, key } => {
                for known in self.hosts.iter_mut().filter(|known| known.host == host) {
                    known.has_key = key.is_some();
                }
                self.send(Event::Hosts(self.hosts.clone()));
            }
            other => tracing::warn!("the demo does not know {other:?}"),
        }
    }

    /// A newer search replaces an older one, which then gets no answer.
    fn answer(&mut self, event: Event) {
        self.later.retain(|(_, event)| !matches!(event, Event::Online { .. }));
        self.later.push((ANSWER, event));
    }

    /// Adds a LoRA that the user has made. Returns its file.
    pub fn keep(&mut self, name: &str, word: &str, steps: u32, preview: Option<PathBuf>) -> String {
        let plain = |c: char| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' };
        let file = format!("{}.safetensors", name.chars().map(plain).collect::<String>());
        let copy = self.previews.join(format!("{:x}.png", hash(&file)));
        let preview = preview.filter(|preview| std::fs::copy(preview, &copy).is_ok());
        self.put(Addon {
            version: format!("{steps} steps"),
            trigger_words: if word.is_empty() { Vec::new() } else { vec![word.into()] },
            preview: preview.map(|_| copy),
            ..addon(AddonKind::Lora, &file, name, Some(Family::ZImage), 86_000_000)
        });
        file
    }

    fn put(&mut self, addon: Addon) {
        let is_same = |known: &&mut Addon| known.kind == addon.kind && known.file == addon.file;
        match self.addons.iter_mut().find(is_same) {
            Some(known) => *known = addon.clone(),
            None => self.addons.push(addon.clone()),
        }
        self.send(Event::Addon(addon));
    }

    fn search(&self, query: &OnlineQuery, cursor: Option<&OnlineCursor>) -> OnlinePage {
        let text = query.text.to_lowercase();
        let family = |index: usize| &query.families[index % query.families.len()];
        let mut models: Vec<OnlineModel> = (0..60)
            .map(|index| invented(index, query.kind, family(index)))
            .filter(|model| text.split_whitespace().all(|w| model.name.to_lowercase().contains(w)))
            .collect();
        match query.sort {
            OnlineSort::MostDownloaded => {}
            OnlineSort::HighestRated => models.sort_by_key(|model| model.id % 13),
            OnlineSort::Newest => models.reverse(),
        }
        let start = cursor.and_then(|cursor| cursor.0.get(SITE)?.parse().ok()).unwrap_or(0);
        let next = (start + PAGE < models.len())
            .then(|| OnlineCursor([(SITE.to_owned(), (start + PAGE).to_string())].into()));
        let mut page: Vec<OnlineModel> = models.into_iter().skip(start).take(PAGE).collect();
        let found = page.len();
        page.retain(|model| self.show_adult || !model.adult);
        let hidden = (found - page.len()) as u32;
        let second = self.hosts.iter().any(|host| host.host == "civitai.red" && host.enabled);
        let problem = ("civitai.red".to_owned(), "The site did not answer in time.".to_owned());
        let problems = if second { vec![problem] } else { Vec::new() };
        OnlinePage { models: page, next, hidden, problems }
    }

    fn find(&mut self, source: &AddonSource) -> Option<&mut Download> {
        self.downloads.iter_mut().find(|download| download.source() == *source)
    }

    fn download(&mut self, model: OnlineModel, version: u64) {
        let Some(version) = model.versions.iter().find(|v| v.id == version).cloned() else {
            return;
        };
        let source = model.source(&version);
        // Newer files need a key, as on the real site.
        if model.id % 2 == 1 && !self.has_key(&model.host) {
            let message =
                format!("{} asks for an account. Add an API key for it and try again.", model.host);
            self.send(Event::AddonDownload { source, state: ModelState::Failed { message } });
            return;
        }
        match self.find(&source) {
            Some(download) => download.active = true,
            None => self.downloads.push(Download { model, version, done: 0, active: true }),
        }
        self.send(Event::AddonDownload { source, state: ModelState::Waiting });
    }

    pub fn tick(&mut self) {
        for (ticks, _) in &mut self.later {
            *ticks = ticks.saturating_sub(1);
        }
        for (_, event) in self.later.extract_if(.., |(ticks, _)| *ticks == 0) {
            let _ = self.events.send(event);
        }
        let Some(at) = self.downloads.iter().position(|download| download.active) else { return };
        let download = &mut self.downloads[at];
        let (source, total) = (download.source(), download.version.size);
        download.done += total / DOWNLOAD;
        if download.done < total {
            let (done, bytes_per_second) = (download.done, total / DOWNLOAD * 10);
            let state = ModelState::Downloading { done, total, bytes_per_second };
            self.send(Event::AddonDownload { source, state });
            return;
        }
        let Download { model, version, .. } = self.downloads.remove(at);
        let file = version.file_name.clone();
        let new = Addon {
            version: version.name,
            sha256: Some(version.sha256),
            trigger_words: version.trigger_words,
            tags: model.tags,
            preview: self.draw_preview(&file),
            source: Some(source.clone()),
            sell_images: model.sell_images,
            adult: model.adult,
            strength: 0.8,
            ..addon(model.kind, &file, &model.name, Some(version.family), version.size)
        };
        self.put(new);
        self.send(Event::AddonDownload { source, state: ModelState::Installed });
        self.notice(NoticeLevel::Info, &format!("{} is ready to use.", model.name));
    }
}

impl Download {
    fn source(&self) -> AddonSource {
        self.model.source(&self.version)
    }
}
