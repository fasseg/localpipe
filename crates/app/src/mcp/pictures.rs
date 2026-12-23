//! Pictures: from words, from other pictures, edited and enlarged.

use std::ops::RangeInclusive;
use std::sync::Arc;

use lp_core::JobSpec;
use lp_core::agent::Overview;

use super::answer::Answer;
use super::look;
use super::params::{EditPicture, EnlargePicture, How, Lora, MakePictures, Picture};
use super::shop::{Shop, Told};
use super::work::{Caller, Maker, Work, Works};
use crate::state::actions;
use crate::state::create::{Blocked, Create, LoraState, Message, Source};
use crate::state::made::Made;
use crate::state::workflow::{Base, MAX_PICTURES, Task, Use, workflow};

const MOST: u32 = 8;
const SIDES: RangeInclusive<u32> = 256..=2048;
/// Larger ones repeat things in the picture and need too much memory.
const MOST_PIXELS: u32 = 2_100_000;
/// More digits than the form takes.
const SEEDS: RangeInclusive<u64> = 0..=999_999_999_999_999_999;

/// A mistake here is one of the agent, so the sentence says what is right.
pub fn check<T: PartialOrd + std::fmt::Display>(
    name: &str,
    value: Option<T>,
    range: &RangeInclusive<T>,
) -> Told<()> {
    if value.is_none_or(|value| range.contains(&value)) {
        return Ok(());
    }
    Err(format!("`{name}` has to be between {} and {}.", range.start(), range.end()))
}

/// Waits for a work and says what became of it.
pub async fn answer(
    shop: &Arc<Shop>,
    work: &Work,
    seconds: Option<u64>,
    caller: &Caller,
) -> Told<Answer> {
    work.wait(seconds, caller).await;
    let report = work.report();
    let mut answer = Answer::new(&report);
    answer.is_error = report.status == "failed";
    if matches!(report.status, "finished" | "failed") {
        answer.pictures = look::preview(shop, &report.results).await;
    }
    Ok(answer)
}

/// What the form on the Create page is filled with.
pub struct Wish<'a> {
    pub words: &'a str,
    pub preset: Option<&'static str>,
    pub base: Base,
    pub count: u32,
    pub seed: Option<u64>,
    pub size: Option<(u32, u32)>,
    pub loras: &'a [Lora],
    pub sources: Vec<Source>,
    pub purpose: Use,
    pub strength: Option<f64>,
}

impl<'a> Wish<'a> {
    /// One picture from words alone.
    pub fn new(words: &'a str, preset: Option<&'static str>, base: Base) -> Self {
        Self {
            words,
            preset,
            base,
            count: 1,
            seed: None,
            size: None,
            loras: &[],
            sources: Vec::new(),
            purpose: Use::Change,
            strength: None,
        }
    }

    /// Refuses what cannot be made, so that nothing is made for nothing.
    pub fn specs(self, shop: &Shop, stock: &Overview) -> Told<Vec<JobSpec>> {
        let known = shop.known(stock);
        let mut form = Create { seed_locked: self.seed.is_some(), ..Create::default() };
        form.editor = shop.editor(stock);
        form.update(Message::Model(self.base), known);
        form.prompt = iced::widget::text_editor::Content::with_text(self.words.trim());
        if self.preset.is_some() {
            form.update(Message::Preset(self.preset.map(str::to_owned)), known);
        }
        let from_pictures = !self.sources.is_empty();
        for (index, source) in self.sources.into_iter().enumerate() {
            form.set_source(index, source);
        }
        if from_pictures {
            form.update(Message::Use(self.purpose), known);
        }
        if let Some(strength) = self.strength {
            let is_change = self.purpose == Use::Change;
            let message = if is_change { Message::Strength } else { Message::Control };
            form.update(message(strength), known);
        }
        if let Some((width, height)) = self.size {
            form.update(Message::Size(width, height), known);
        }
        form.update(Message::Images(self.count), known);
        if let Some(seed) = self.seed {
            form.update(Message::Seed(seed.to_string()), known);
        }
        let base = form.base();
        for (index, lora) in self.loras.iter().enumerate() {
            usable(&form, known.lora_state(&lora.file, &base), &lora.file)?;
            form.update(Message::AddLora(lora.file.clone()), known);
            if let Some(strength) = lora.strength {
                let hundredths = (strength * 100.0).round() as i32;
                form.update(Message::LoraStrength(index, hundredths), known);
            }
        }
        shop.need_engine(&[form.workflow()], stock)?;
        form.specs(known).map_err(|blocked| explain(&blocked))
    }
}

fn usable(form: &Create, state: LoraState, file: &str) -> Told<()> {
    let family = match state {
        LoraState::Fits | LoraState::Partly(_) => return Ok(()),
        LoraState::NotInstalled => {
            return Err(format!("There is no LoRA {file}. Use the `file` of one from `overview`."));
        }
        LoraState::UnknownFamily => {
            return Err(format!(
                "Nobody knows which model the LoRA {file} is for. The user can set it on the \
                 LoRAs page of localpipe."
            ));
        }
        LoraState::WrongModel(family) => family,
    };
    let model = match form.base() {
        Base::ZImage => "z_image".into(),
        Base::Qwen => "qwen_image".into(),
        Base::Flux => "flux".into(),
        Base::Checkpoint(file) => file,
    };
    Err(format!(
        "The LoRA {file} is made for {} and does not work with {model}. Choose another `model` or \
         leave it out.",
        family.name()
    ))
}

fn explain(blocked: &Blocked) -> String {
    match blocked {
        Blocked::EmptyPrompt => "The description is empty. Say what the picture shows.",
        Blocked::InvalidSeed => "The seed cannot be used. Leave it out for a random one.",
        Blocked::ModelMissing(_) | Blocked::CheckpointMissing => {
            "The model is not installed. `overview` shows those that are."
        }
        Blocked::PictureMissing | Blocked::PictureLoading | Blocked::EmptyMask => {
            "The picture cannot be read. Use another one."
        }
    }
    .into()
}

pub async fn make(shop: &Arc<Shop>, params: MakePictures, caller: &Caller) -> Told<Answer> {
    check("count", params.count, &(1..=MOST))?;
    check("seed", params.seed, &SEEDS)?;
    check("width", params.width, &SIDES)?;
    check("height", params.height, &SIDES)?;
    check("strength", params.strength, &(0.1..=1.0))?;
    for lora in &params.loras {
        check("strength", lora.strength, &(-1.0..=2.0))?;
    }
    let size = match (params.width, params.height) {
        (Some(width), Some(height)) if width * height > MOST_PIXELS => {
            return Err("This is too large. Make it with about one megapixel, for example 1360 x \
                        768, then use `enlarge_picture`."
                .into());
        }
        (Some(width), Some(height)) => Some((width, height)),
        (None, None) => params.shape.map(|shape| shape.value()),
        _ => return Err("Give both `width` and `height`, or `shape` instead.".into()),
    };
    if params.start_from.is_none() && (params.how.is_some() || params.strength.is_some()) {
        return Err("`how` and `strength` only work together with `start_from`.".into());
    }

    let stock = shop.stock().await?;
    let base = match &params.model {
        Some(model) => shop.base(model, &stock)?,
        None => shop.usual_base(&stock),
    };
    let how = params.how.unwrap_or(How::Change).value();
    let can = params.start_from.is_none() || workflow(base.engine(), Task::With(how), 1).is_some();
    if params.model.is_some() && !can {
        return Err("This model cannot start from a picture in this way. Leave out `model`, or \
                    use `edit_picture` to change a picture with words."
            .into());
    }
    let source = match &params.start_from {
        Some(picture) => Some(shop.picture(picture).await?),
        None => None,
    };
    let wish = Wish {
        count: params.count.unwrap_or(1),
        seed: params.seed,
        size,
        loras: &params.loras,
        sources: source.into_iter().collect(),
        purpose: how,
        strength: params.strength,
        ..Wish::new(&params.description, params.kind.and_then(|kind| kind.value()), base)
    };
    let specs = wish.specs(shop, &stock)?;
    let next = "Look at the preview. Use the id of a result in the other tools, for example in \
                `edit_picture` or `make_game_asset`, or copy it into the project with \
                `export_asset`.";
    start(shop, specs, next, params.wait_seconds, caller).await
}

async fn start(
    shop: &Arc<Shop>,
    specs: Vec<JobSpec>,
    next: &'static str,
    seconds: Option<u64>,
    caller: &Caller,
) -> Told<Answer> {
    let title = specs.first().map_or_else(String::new, |spec| spec.title.clone());
    let run = |maker: Maker| async move {
        maker.make_all("Make the picture", specs).await?;
        maker.suggest(next);
        Ok(())
    };
    let work = Works::start(shop, caller, &title, 1, run)?;
    answer(shop, &work, seconds, caller).await
}

pub async fn edit(shop: &Arc<Shop>, params: EditPicture, caller: &Caller) -> Told<Answer> {
    check("count", params.count, &(1..=MOST))?;
    check("seed", params.seed, &SEEDS)?;
    if !(1..=MAX_PICTURES).contains(&params.pictures.len()) {
        return Err(format!("`pictures` needs 1 to {MAX_PICTURES} pictures."));
    }
    let stock = shop.stock().await?;
    let base = match &params.model {
        Some(model) => shop.base(model, &stock)?,
        None => shop.editor(&stock),
    };
    if !base.supports(Use::Edit) {
        return Err("Only `qwen_image` and `flux` can edit with words.".into());
    }
    let mut sources = Vec::new();
    for picture in &params.pictures {
        sources.push(shop.picture(picture).await?);
    }
    let wish = Wish {
        count: params.count.unwrap_or(1),
        seed: params.seed,
        sources,
        purpose: Use::Edit,
        ..Wish::new(&params.instruction, None, base)
    };
    let specs = wish.specs(shop, &stock)?;
    let next = "Look at the preview. If something else has changed too, say in the instruction \
                what has to stay.";
    start(shop, specs, next, params.wait_seconds, caller).await
}

pub async fn enlarge(shop: &Arc<Shop>, params: EnlargePicture, caller: &Caller) -> Told<Answer> {
    let stock = shop.stock().await?;
    let source = shop.picture(&params.picture).await?;
    let job = match params.picture {
        Picture::Result(id) => Some(shop.result(id).await?).filter(|job| Made::of(job).is_some()),
        Picture::File(_) => None,
    };
    let spec = match (&job, params.description.as_deref().map(str::trim)) {
        (Some(job), _) => actions::upscale(job),
        (None, Some(words)) if !words.is_empty() => actions::upscale_file(&source, words),
        _ => return Err("Say in `description` what this picture shows.".into()),
    };
    let Some(spec) = spec else {
        return Err("This picture is as large as it can get already, about 4 megapixels.".into());
    };
    shop.need_engine(&[&spec.workflow], &stock)?;
    let next = "Use its id in the other tools, or copy it into the project with `export_asset`.";
    start(shop, vec![spec], next, params.wait_seconds, caller).await
}
