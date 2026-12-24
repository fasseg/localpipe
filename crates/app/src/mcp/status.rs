//! What is there already: models, LoRAs, results and works.

use std::path::PathBuf;
use std::sync::Arc;

use lp_core::agent::{Ask, Seen};
use lp_core::asset::is_tool_job;
use lp_core::training::is_run;
use lp_core::{AddonKind, JobStatus, Movement};
use serde::Serialize;

use super::answer::{Answer, Entry, word};
use super::params::ListResults;
use super::pictures::check;
use super::shop::{Shop, Told};
use crate::format::plain;
use crate::state::create::LoraState;
use crate::state::workflow::Base;

/// A line that gets longer than this says nothing more to an agent.
const LINE: usize = 100;
/// More LoRAs than this only fill the context of the agent.
const MOST_LORAS: usize = 60;
/// How many results are searched.
const SEARCHED: usize = 500;

#[derive(Serialize)]
struct Overview {
    ready: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    problems: Vec<String>,
    /// The first folder is where relative paths begin.
    folders: Vec<PathBuf>,
    engine_of_project: Option<&'static str>,
    app_is_open: bool,
    picture_models: Vec<PictureModel>,
    model_makers: Vec<ModelMaker>,
    /// Ids of what characters can do, by kind.
    movements: Vec<String>,
    loras: Vec<Lora>,
    #[serde(skip_serializing_if = "Option::is_none")]
    more_loras: Option<usize>,
    missing_models: Vec<String>,
    working: Vec<String>,
    works: Vec<String>,
    usual_times: [&'static str; 9],
}

#[derive(Serialize)]
struct PictureModel {
    model: String,
    good_for: &'static str,
    installed: bool,
}

#[derive(Serialize)]
struct ModelMaker {
    model: &'static str,
    good_for: &'static str,
    installed: bool,
}

#[derive(Serialize)]
struct Lora {
    file: String,
    name: String,
    works_with: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    trigger_words: Vec<String>,
    usual_strength: f64,
}

/// Measured on an RX 7800 XT.
const TIMES: [&str; 9] = [
    "picture: 15 s, the first one longer",
    "edit_picture: 30 s to 2 min",
    "enlarge_picture: 45 s",
    "3D model, draft: 30 s",
    "3D model, standard: 1 to 5 min",
    "3D model, fine: 3 to 25 min",
    "prepare, skeleton, export: a few seconds each",
    "material, 1k: 1 min",
    "material, 2k: 4 min",
];

fn kind_of_movement((kind, movements): (&str, &[Movement])) -> String {
    let ids: Vec<&str> = movements.iter().map(|movement| movement.id.as_str()).collect();
    format!("{kind}: {}", ids.join(", "))
}

pub async fn overview(shop: &Arc<Shop>) -> Told<Answer> {
    let stock = shop.stock().await?;
    let installed = |workflow: &str| shop.need_engine(&[workflow], &stock).is_ok();
    let bases = [
        ("z_image", Base::ZImage, "realistic people, places and things, fast"),
        ("qwen_image", Base::Qwen, "readable text in pictures, edits with words, slower"),
        ("flux", Base::Flux, "fine detail, edits with words"),
    ];
    let mut picture_models: Vec<PictureModel> = bases
        .iter()
        .map(|(model, base, good_for)| {
            let installed = shop.has(base, &stock);
            PictureModel { model: (*model).into(), good_for, installed }
        })
        .collect();
    let checkpoints = shop.checkpoints(&stock);
    let good_for = "its own style, and LoRAs for SDXL";
    picture_models.extend(checkpoints.iter().cloned().map(|model| PictureModel {
        model,
        good_for,
        installed: true,
    }));

    let known = shop.known(&stock);
    let bases = bases.into_iter().map(|(name, base, _)| (name.to_owned(), base));
    let bases: Vec<(String, Base)> = bases
        .chain(checkpoints.into_iter().map(|file| (file.clone(), Base::Checkpoint(file))))
        .collect();
    let all = stock.addons.iter().filter(|addon| addon.kind == AddonKind::Lora);
    let mut loras: Vec<Lora> = all
        .map(|addon| {
            let fits = |(_, base): &&(String, Base)| {
                matches!(
                    known.lora_state(&addon.file, base),
                    LoraState::Fits | LoraState::Partly(_)
                )
            };
            Lora {
                file: addon.file.clone(),
                name: plain(&addon.name, LINE),
                works_with: bases.iter().filter(fits).map(|(name, _)| name.clone()).collect(),
                trigger_words: addon.trigger_words.iter().map(|w| plain(w, LINE)).collect(),
                usual_strength: f64::from((addon.strength * 100.0).round()) / 100.0,
            }
        })
        .collect();
    let more_loras = loras.len().checked_sub(MOST_LORAS).filter(|more| *more > 0);
    loras.truncate(MOST_LORAS);

    let problems: Vec<String> =
        [shop.need_engine(&[], &stock).err(), shop.need_tools(&stock).err()]
            .into_iter()
            .flatten()
            .collect();
    let missing = shop
        .catalog
        .models
        .iter()
        .filter(|model| shop.templates.need(&model.id) && !stock.models.contains(&model.id));
    let overview = Overview {
        ready: problems.is_empty(),
        problems,
        folders: shop.folders.allowed().to_vec(),
        engine_of_project: shop.folders.engine().map(|engine| engine.name()),
        app_is_open: stock.app_is_open,
        picture_models,
        model_makers: vec![
            ModelMaker {
                model: "trellis2",
                good_for: "everything, best for characters and buildings",
                installed: installed("image_to_3d"),
            },
            ModelMaker {
                model: "pixal3d",
                good_for: "props with writing or small parts, closer to the picture",
                installed: installed("image_to_3d_pixal"),
            },
        ],
        movements: Movement::groups().map(kind_of_movement).collect(),
        loras,
        more_loras,
        missing_models: missing.map(|model| format!("{}: {}", model.name, model.purpose)).collect(),
        working: stock.active.iter().map(in_words).collect(),
        works: shop.works.unfinished().iter().map(|w| format!("{}: {}", w.id, w.title())).collect(),
        usual_times: TIMES,
    };
    Ok(Answer::new(&overview))
}

/// "Rusty lantern (model), Refine shape, for Claude Code"
fn in_words(seen: &Seen) -> String {
    let spec = &seen.job.spec;
    let is = match spec.training {
        Some(_) if is_run(&seen.job) => {
            "the user trains a LoRA, which takes a while and only the user can pause"
        }
        Some(_) => "for a LoRA of the user",
        None => word(&seen.job).unwrap_or("job"),
    };
    let state = match (&seen.job.status, &seen.progress) {
        (JobStatus::Queued, _) => format!("waits for {} others", seen.ahead),
        (_, Some(progress)) => progress.stage.clone(),
        _ => "running".into(),
    };
    let on = if is_tool_job(&spec.workflow) { "" } else { ", on the graphics card" };
    let agent = spec.agent.as_ref().map_or_else(String::new, |agent| format!(", for {agent}"));
    format!("{} ({is}), {state}{on}{agent}", plain(&spec.title, LINE))
}

#[derive(Serialize)]
struct List {
    results: Vec<Entry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

pub async fn results(shop: &Arc<Shop>, params: ListResults) -> Told<Answer> {
    let limit = params.limit.unwrap_or(20);
    check("limit", Some(limit), &(1..=100))?;
    let search = params.search.map(|text| text.trim().to_lowercase()).filter(|t| !t.is_empty());
    // The newest ones can be test pictures of a training, which do not count.
    let seen = shop.look(Ask::Results { limit: SEARCHED }).await?;
    let library = shop.paths.library();
    let fits = |seen: &&Seen| {
        let spec = &seen.job.spec;
        search.as_ref().is_none_or(|words| {
            let text = format!("{} {}", spec.title, spec.written_prompt.as_deref().unwrap_or(""));
            text.to_lowercase().contains(words)
        })
    };
    let entry = |seen: &Seen| Some(Entry::of(&seen.job, &library)?.dated(&seen.job));
    let results: Vec<Entry> = seen.iter().filter(fits).filter_map(entry).take(limit).collect();
    let note = match (&search, results.is_empty()) {
        (_, false) => None,
        (Some(_), true) => Some(format!("None of the newest {SEARCHED} results has these words.")),
        (None, true) => Some("The library is empty. `make_game_asset` is a good start.".into()),
    };
    Ok(Answer::new(&List { results, note }))
}
