//! The form on the Create page.

use std::hash::{BuildHasher, RandomState};
use std::path::PathBuf;

use iced::widget::text_editor;
use image::GrayImage;
use lp_core::{Addon, AddonKind, Family, Fit, Job, JobId, JobSpec, LoraUse, ParamValue, Preset};

use super::made::Made;
use super::mask::Mask;
use super::workflow::{
    Base, Engine, MAX_PICTURES, Task, Use, default_family, fit_size, snap_size, workflow,
};

pub const MAX_IMAGES: u32 = 16;
pub const STEPS: std::ops::RangeInclusive<u32> = 4..=20;
pub const DEFAULT_STEPS: u32 = 8;
pub const FLUX_STEPS: std::ops::RangeInclusive<u32> = 8..=40;
pub const DEFAULT_FLUX_STEPS: u32 = 16;
pub const SDXL_STEPS: std::ops::RangeInclusive<u32> = 10..=60;
pub const CFG: std::ops::RangeInclusive<f64> = 1.0..=12.0;
/// How much of the picture changes, on the scale of the slider.
pub const STRENGTH: std::ops::RangeInclusive<f64> = 0.1..=1.0;
const DEFAULT_STRENGTH: f64 = 0.6;
pub const CONTROL: std::ops::RangeInclusive<f64> = 0.1..=1.0;
const DEFAULT_CONTROL: f64 = 0.8;
/// In hundredths, so that values stay exact.
pub const LORA_STRENGTH: std::ops::RangeInclusive<i32> = -100..=200;
/// Leaves room below `i64::MAX` for consecutive seeds.
const MAX_SEED_DIGITS: usize = 18;

pub struct Shape {
    pub name: &'static str,
    pub ratio: &'static str,
    pub size: (u32, u32),
}

/// About one megapixel each, which is what the image models were trained on.
pub const SHAPES: [Shape; 4] = [
    Shape { name: "Square", ratio: "1:1", size: (1024, 1024) },
    Shape { name: "Portrait", ratio: "3:4", size: (880, 1168) },
    Shape { name: "Landscape", ratio: "4:3", size: (1168, 880) },
    Shape { name: "Wide", ratio: "16:9", size: (1360, 768) },
];

/// The engine's name and the usual one.
pub const SAMPLERS: [(&str, &str); 6] = [
    ("dpmpp_2m_sde", "DPM++ 2M SDE"),
    ("dpmpp_2m", "DPM++ 2M"),
    ("dpmpp_sde", "DPM++ SDE"),
    ("euler_ancestral", "Euler a"),
    ("euler", "Euler"),
    ("lcm", "LCM"),
];
pub const SCHEDULERS: [(&str, &str); 6] = [
    ("karras", "Karras"),
    ("normal", "Normal"),
    ("simple", "Simple"),
    ("sgm_uniform", "SGM uniform"),
    ("exponential", "Exponential"),
    ("beta", "Beta"),
];

/// What the large canvas shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// Follows the running job, then its result.
    Latest,
    Job(JobId),
    /// The starting picture, with the brush for the area to repaint.
    Mask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    EmptyPrompt,
    InvalidSeed,
    /// Id of the first missing model.
    ModelMissing(String),
    CheckpointMissing,
    PictureMissing,
    PictureLoading,
    EmptyMask,
}

#[derive(Debug, Clone)]
pub enum Message {
    Prompt(text_editor::Action),
    /// Replaces the prompt.
    Example(&'static str),
    /// Puts a trigger word at the end of the prompt.
    Insert(String),
    Model(Base),
    Preset(Option<String>),
    ToggleFullText,
    /// Switches off everything that [`Create::extras`] lists.
    OnlyPrompt,
    Use(Use),
    Strength(f64),
    Control(f64),
    RemovePicture(usize),
    Size(u32, u32),
    /// Takes the shape of the starting picture.
    SizeOfPicture,
    Images(u32),
    Seed(String),
    RollSeed,
    ToggleSeedLock,
    AddLora(String),
    RemoveLora(usize),
    ToggleLora(usize),
    LoraStrength(usize, i32),
    ToggleAdvanced,
    Steps(u32),
    FluxSteps(u32),
    SdxlSteps(u32),
    Cfg(f64),
    Sampler(String),
    Scheduler(String),
    Negative(String),
    Show(Shown),
}

/// A picture that a job starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    /// Relative to the library.
    pub path: String,
    pub size: Measured,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measured {
    Pending,
    Known(u32, u32),
    /// The file is gone or damaged.
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LoraRow {
    pub file: String,
    pub strength: i32,
    pub on: bool,
}

/// Whether a LoRA in the list takes part in the next image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoraState {
    Fits,
    /// Made for another variant of the same model family.
    Partly(Family),
    /// Made for this other family.
    WrongModel(Family),
    UnknownFamily,
    NotInstalled,
}

impl LoraState {
    pub fn is_usable(&self) -> bool {
        matches!(self, Self::Fits | Self::Partly(_))
    }
}

/// What the form has to look up.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    pub presets: &'a [Preset],
    pub addons: &'a [Addon],
}

impl<'a> Known<'a> {
    pub fn preset(&self, id: &str) -> Option<&'a Preset> {
        self.presets.iter().find(|preset| preset.id == id)
    }

    pub fn addon(&self, kind: AddonKind, file: &str) -> Option<&'a Addon> {
        self.addons.iter().find(|addon| addon.kind == kind && addon.file == file)
    }

    pub fn family(&self, base: &Base) -> Family {
        let checkpoint = match base {
            Base::Checkpoint(file) => self.addon(AddonKind::Checkpoint, file),
            _ => None,
        };
        checkpoint.and_then(|c| c.family.clone()).unwrap_or(default_family(base.engine()))
    }

    pub fn lora_state(&self, file: &str, base: &Base) -> LoraState {
        let Some(addon) = self.addon(AddonKind::Lora, file) else {
            return LoraState::NotInstalled;
        };
        let Some(family) = &addon.family else { return LoraState::UnknownFamily };
        match family.fits(&self.family(base)) {
            Fit::Yes => LoraState::Fits,
            Fit::Partly => LoraState::Partly(family.clone()),
            Fit::No => LoraState::WrongModel(family.clone()),
        }
    }
}

/// Settings that only SDXL models have.
#[derive(Debug, Clone, PartialEq)]
pub struct Sdxl {
    pub steps: u32,
    pub cfg: f64,
    pub sampler: String,
    pub scheduler: String,
    pub negative: String,
}

impl Default for Sdxl {
    fn default() -> Self {
        Self {
            steps: 28,
            cfg: 5.5,
            sampler: SAMPLERS[0].0.into(),
            scheduler: SCHEDULERS[0].0.into(),
            negative: String::new(),
        }
    }
}

pub struct Create {
    pub prompt: text_editor::Content,
    /// The model the user picked. [`Create::base`] is the one that is used.
    pub chosen: Base,
    /// Edits with words when the picked model cannot.
    pub editor: Base,
    pub preset: Option<String>,
    pub full_text: bool,
    pub sources: Vec<Source>,
    /// An imported picture is being prepared for this place.
    pub importing: Option<usize>,
    pub purpose: Use,
    /// The purpose had to change with the model.
    pub purpose_changed: bool,
    pub strength: f64,
    pub control: f64,
    pub mask: Option<Mask>,
    /// The file that a reused job took its mask from, until it is loaded.
    pub mask_file: Option<String>,
    /// Generate waits until the mask is on disk.
    pub saving_mask: bool,
    pub size: (u32, u32),
    pub size_of_picture: bool,
    pub loras: Vec<LoraRow>,
    pub images: u32,
    pub seed: String,
    pub seed_locked: bool,
    pub advanced: bool,
    pub steps: u32,
    pub flux_steps: u32,
    pub sdxl: Sdxl,
    pub shown: Shown,
}

impl Default for Create {
    fn default() -> Self {
        Self {
            prompt: text_editor::Content::new(),
            chosen: Base::ZImage,
            editor: Base::Qwen,
            preset: None,
            full_text: false,
            sources: Vec::new(),
            importing: None,
            purpose: Use::Change,
            purpose_changed: false,
            strength: DEFAULT_STRENGTH,
            control: DEFAULT_CONTROL,
            mask: None,
            mask_file: None,
            saving_mask: false,
            size: SHAPES[0].size,
            size_of_picture: true,
            loras: Vec::new(),
            images: 1,
            seed: random_seed().to_string(),
            seed_locked: false,
            advanced: false,
            steps: DEFAULT_STEPS,
            flux_steps: DEFAULT_FLUX_STEPS,
            sdxl: Sdxl::default(),
            shown: Shown::Latest,
        }
    }
}

impl Create {
    pub fn update(&mut self, message: Message, known: Known<'_>) {
        match message {
            Message::Prompt(action) => self.prompt.perform(action),
            Message::Example(prompt) => self.set_prompt(prompt),
            Message::Insert(words) => {
                let text = self.prompt.text();
                let text = text.trim_end();
                let separator = if text.is_empty() { "" } else { ", " };
                self.set_prompt(&format!("{}{separator}{words}", text.trim_end_matches(',')));
            }
            Message::Model(base) => {
                self.purpose_changed = false;
                if !self.sources.is_empty() && !base.supports(self.purpose) {
                    self.purpose = first_use(&base);
                    self.purpose_changed = true;
                    self.shown = self.shown_without_mask();
                }
                self.chosen = base;
            }
            Message::Preset(id) => {
                if let Some(preset) = id.as_deref().and_then(|id| known.preset(id)) {
                    self.size = (preset.width, preset.height);
                }
                self.full_text &= id.is_some();
                self.preset = id;
            }
            Message::ToggleFullText => self.full_text = !self.full_text,
            Message::OnlyPrompt => {
                (self.preset, self.full_text) = (None, false);
                self.sources.clear();
                (self.mask, self.mask_file, self.saving_mask) = (None, None, false);
                self.purpose_changed = false;
                self.shown = self.shown_without_mask();
                self.loras.iter_mut().for_each(|row| row.on = false);
                self.sdxl.negative.clear();
                self.seed_locked = false;
                self.advance_seed();
            }
            Message::Use(purpose) => {
                self.purpose = purpose;
                self.purpose_changed = false;
                self.shown = self.shown_without_mask();
                self.prepare_mask();
                if purpose == Use::Repaint {
                    self.shown = Shown::Mask;
                }
            }
            Message::Strength(value) => self.strength = clamp(value, STRENGTH),
            Message::Control(value) => self.control = clamp(value, CONTROL),
            Message::RemovePicture(index) => {
                if index < self.sources.len() {
                    self.sources.remove(index);
                }
                if index == 0 {
                    (self.mask, self.mask_file) = (None, None);
                    self.shown = self.shown_without_mask();
                    self.prepare_mask();
                }
            }
            Message::Size(width, height) => {
                self.size = (width, height);
                self.size_of_picture = false;
            }
            Message::SizeOfPicture => self.size_of_picture = true,
            Message::Images(images) => self.images = images.clamp(1, MAX_IMAGES),
            Message::Seed(text) => {
                self.seed =
                    text.chars().filter(char::is_ascii_digit).take(MAX_SEED_DIGITS).collect();
                // Someone who types a seed wants to keep it.
                self.seed_locked = true;
            }
            Message::RollSeed => self.seed = random_seed().to_string(),
            Message::ToggleSeedLock => self.seed_locked = !self.seed_locked,
            Message::AddLora(file) => {
                if !self.loras.iter().any(|row| row.file == file) {
                    let strength = known.addon(AddonKind::Lora, &file).map_or(1.0, |a| a.strength);
                    let strength = to_hundredths(strength);
                    self.loras.push(LoraRow { file, strength, on: true });
                }
            }
            Message::RemoveLora(index) => {
                if index < self.loras.len() {
                    self.loras.remove(index);
                }
            }
            Message::ToggleLora(index) => {
                if let Some(row) = self.loras.get_mut(index) {
                    row.on = !row.on;
                }
            }
            Message::LoraStrength(index, strength) => {
                if let Some(row) = self.loras.get_mut(index) {
                    row.strength = strength.clamp(*LORA_STRENGTH.start(), *LORA_STRENGTH.end());
                }
            }
            Message::ToggleAdvanced => self.advanced = !self.advanced,
            Message::Steps(steps) => self.steps = steps.clamp(*STEPS.start(), *STEPS.end()),
            Message::FluxSteps(steps) => {
                self.flux_steps = steps.clamp(*FLUX_STEPS.start(), *FLUX_STEPS.end());
            }
            Message::SdxlSteps(steps) => {
                self.sdxl.steps = steps.clamp(*SDXL_STEPS.start(), *SDXL_STEPS.end());
            }
            Message::Cfg(cfg) => self.sdxl.cfg = round(clamp(cfg, CFG), 10.0),
            Message::Sampler(sampler) => self.sdxl.sampler = sampler,
            Message::Scheduler(scheduler) => self.sdxl.scheduler = scheduler,
            Message::Negative(text) => self.sdxl.negative = text,
            Message::Show(shown) => self.shown = shown,
        }
    }

    fn set_prompt(&mut self, text: &str) {
        self.prompt = text_editor::Content::with_text(text);
        let end = text_editor::Motion::DocumentEnd;
        self.prompt.perform(text_editor::Action::Move(end));
    }

    fn shown_without_mask(&self) -> Shown {
        if self.shown == Shown::Mask { Shown::Latest } else { self.shown }
    }

    /// The model that is used. Some things only one model can do.
    pub fn base(&self) -> Base {
        if self.sources.is_empty() || self.chosen.supports(self.purpose) {
            return self.chosen.clone();
        }
        if self.purpose == Use::Edit { self.editor.clone() } else { Base::ZImage }
    }

    pub fn task(&self) -> Task {
        if self.sources.is_empty() { Task::Text } else { Task::With(self.purpose) }
    }

    pub fn is_repainting(&self) -> bool {
        self.task() == Task::With(Use::Repaint)
    }

    pub fn workflow(&self) -> &'static str {
        workflow(self.base().engine(), self.task(), self.sources.len()).unwrap_or("text_to_image")
    }

    /// Pictures that the next job uses.
    pub fn used_sources(&self) -> &[Source] {
        let count = if self.purpose == Use::Edit { self.sources.len() } else { 1 };
        &self.sources[..count.min(self.sources.len())]
    }

    /// Adds a picture or replaces the one at `index`.
    pub fn set_source(&mut self, index: usize, source: Source) {
        let first = index == 0;
        if index < self.sources.len() {
            self.sources[index] = source;
        } else if self.sources.len() < MAX_PICTURES {
            self.sources.push(source);
        }
        if first {
            self.size_of_picture = true;
            (self.mask, self.mask_file) = (None, None);
            if first_use(&self.chosen) == Use::Edit {
                self.purpose = Use::Edit;
            }
            self.prepare_mask();
        }
    }

    pub fn measured(&mut self, path: &str, size: Option<(u32, u32)>) {
        for source in self.sources.iter_mut().filter(|source| source.path == path) {
            source.size = size.map_or(Measured::Failed, |(w, h)| Measured::Known(w, h));
        }
        if let Some(size) = self.picture_size()
            && fit_size(size, self.base().grid()) == self.size
        {
            self.size_of_picture = true;
        }
        self.prepare_mask();
    }

    fn picture_size(&self) -> Option<(u32, u32)> {
        match self.sources.first()?.size {
            Measured::Known(width, height) => Some((width, height)),
            _ => None,
        }
    }

    fn prepare_mask(&mut self) {
        if self.is_repainting()
            && self.mask.is_none()
            && let Some(size) = self.picture_size()
        {
            self.mask = Some(Mask::new(size));
        }
    }

    /// Size of the next image.
    pub fn output_size(&self) -> (u32, u32) {
        let grid = self.base().grid();
        match self.picture_size() {
            Some(picture) if self.size_of_picture => fit_size(picture, grid),
            _ => snap_size(self.size, grid),
        }
    }

    pub fn prompt_text(&self) -> String {
        self.prompt.text().trim().to_owned()
    }

    /// The text that the model gets.
    pub fn full_prompt(&self, known: Known<'_>) -> String {
        let prompt = self.prompt_text();
        match self.preset.as_deref().and_then(|id| known.preset(id)) {
            Some(preset) => preset.apply(&prompt),
            None => prompt,
        }
    }

    /// The LoRAs that take part in the next image.
    fn used_loras(&self, known: Known<'_>) -> impl Iterator<Item = &LoraRow> {
        let base = self.base();
        self.loras
            .iter()
            .filter(move |row| row.on && known.lora_state(&row.file, &base).is_usable())
    }

    /// What shapes the next image besides the prompt. It stays from one image to the next, so it
    /// has to be easy to see: otherwise the model seems to remember earlier prompts.
    pub fn extras(&self, known: Known<'_>) -> Vec<String> {
        let count = |number: usize, one: &str| match number {
            0 => None,
            1 => Some(format!("1 {one}")),
            _ => Some(format!("{number} {one}s")),
        };
        let preset = self.preset.as_deref().and_then(|id| known.preset(id));
        let is_checkpoint = matches!(self.base(), Base::Checkpoint(_));
        let has_negative = is_checkpoint && !self.sdxl.negative.trim().is_empty();
        [
            preset.map(|preset| format!("preset {}", preset.name)),
            count(self.used_sources().len(), "picture"),
            count(self.used_loras(known).count(), "LoRA"),
            has_negative.then(|| "negative prompt".into()),
            self.seed_locked.then(|| "fixed seed".into()),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// What an SDXL model should avoid.
    pub fn full_negative(&self, known: Known<'_>) -> String {
        let preset = self.preset.as_deref().and_then(|id| known.preset(id));
        join(&self.sdxl.negative, preset.map_or("", |preset| &preset.negative))
    }

    /// One job per image with consecutive seeds, so that each image can be cancelled alone and
    /// repeated exactly.
    pub fn specs(&self, known: Known<'_>) -> Result<Vec<JobSpec>, Blocked> {
        let base = self.base();
        let written = self.prompt_text();
        for source in self.used_sources() {
            match source.size {
                Measured::Known(..) => {}
                Measured::Pending => return Err(Blocked::PictureLoading),
                Measured::Failed => return Err(Blocked::PictureMissing),
            }
        }
        if self.is_repainting() && self.mask.as_ref().is_none_or(Mask::is_empty) {
            let loading = self.mask_file.is_some();
            return Err(if loading { Blocked::PictureLoading } else { Blocked::EmptyMask });
        }
        if written.is_empty() {
            return Err(Blocked::EmptyPrompt);
        }
        let seed: i64 = self.seed.parse().map_err(|_| Blocked::InvalidSeed)?;

        let (width, height) = self.output_size();
        let prompt = self.full_prompt(known);
        let mut params = vec![
            ("prompt", ParamValue::Text(prompt.clone())),
            ("width", ParamValue::Int(width.into())),
            ("height", ParamValue::Int(height.into())),
        ];
        match &base {
            Base::ZImage => params.push(("steps", ParamValue::Int(self.steps.into()))),
            Base::Flux => params.push(("steps", ParamValue::Int(self.flux_steps.into()))),
            // Works with a fixed schedule.
            Base::Qwen => {}
            Base::Checkpoint(file) => params.extend([
                ("checkpoint", ParamValue::Text(file.clone())),
                ("negative", ParamValue::Text(self.full_negative(known))),
                ("steps", ParamValue::Int(self.sdxl.steps.into())),
                ("cfg", ParamValue::Float(self.sdxl.cfg)),
                ("sampler", ParamValue::Text(self.sdxl.sampler.clone())),
                ("scheduler", ParamValue::Text(self.sdxl.scheduler.clone())),
            ]),
        }
        let picture = |index: usize| {
            ParamValue::Text(self.sources.get(index).map_or(String::new(), |s| s.path.clone()))
        };
        match self.task() {
            // Only these two have the setting.
            Task::Text if matches!(base.engine(), Engine::ZImage | Engine::Sdxl) => {
                params.push(("batch", ParamValue::Int(1)));
            }
            Task::Text | Task::Upscale => {}
            Task::With(Use::Change) => {
                let strength = engine_strength(self.strength, base.engine());
                params.extend([("image", picture(0)), ("strength", ParamValue::Float(strength))]);
            }
            Task::With(Use::Repaint) => {
                let mask = self.mask.as_ref().and_then(|mask| mask.saved.as_ref());
                let mask = mask.map_or(String::new(), |file| file.to_string_lossy().into_owned());
                params.extend([("image", picture(0)), ("mask", ParamValue::Text(mask))]);
            }
            Task::With(Use::Edit) => {
                let names = ["image_1", "image_2", "image_3"];
                let used = names.into_iter().enumerate().take(self.sources.len());
                params.extend(used.map(|(index, name)| (name, picture(index))));
            }
            Task::With(Use::Pose | Use::Depth | Use::Outline) => {
                let control = ParamValue::Float(round(self.control, 100.0));
                params.extend([("image", picture(0)), ("control", control)]);
            }
        }
        let loras: Vec<LoraUse> = self
            .used_loras(known)
            .map(|row| LoraUse { file: row.file.clone(), strength: row.strength as f32 / 100.0 })
            .collect();
        let preset = self.preset.clone().filter(|id| known.preset(id).is_some());

        let spec = |index: u32| JobSpec {
            workflow: self.workflow().into(),
            title: title(&written),
            params: params
                .iter()
                .cloned()
                .chain([("seed", ParamValue::Int(seed + i64::from(index)))])
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
            loras: loras.clone(),
            low_memory: false,
            written_prompt: (written != prompt).then(|| written.clone()),
            preset: preset.clone(),
            agent: None,
            training: None,
        };
        Ok((0..self.images).map(spec).collect())
    }

    /// After a run, so that the next one gives a new image unless the seed is locked.
    pub fn advance_seed(&mut self) {
        if !self.seed_locked {
            self.seed = random_seed().to_string();
        }
    }

    /// Fills the form so that Generate repeats `job` exactly. Does nothing for jobs that this
    /// form cannot make. The caller has to measure the pictures and load the mask.
    pub fn reuse(&mut self, job: &Job, known: Known<'_>) {
        let Some(made) = Made::of(job) else { return };
        self.chosen = made.base();
        self.purpose_changed = false;

        // A preset that has changed since then would give another text.
        let preset = job.spec.preset.as_deref().and_then(|id| known.preset(id));
        let preset = preset.filter(|preset| preset.apply(made.prompt()) == made.full_prompt());
        self.preset = preset.map(|preset| preset.id.clone());
        self.full_text = false;
        self.set_prompt(if preset.is_some() { made.prompt() } else { made.full_prompt() });

        let source = |path: &str| Source { path: path.into(), size: Measured::Pending };
        self.sources = made.sources().into_iter().map(source).collect();
        self.mask = None;
        self.mask_file = made.text("mask").map(str::to_owned);
        self.size = made.size();
        self.size_of_picture = false;
        let mut steps = made.steps();
        match made.task {
            Task::Text => {}
            Task::With(purpose) => {
                self.purpose = purpose;
                if let Some(strength) = made.number("strength") {
                    self.strength = slider_strength(strength, self.chosen.engine());
                }
                if let Some(control) = made.number("control") {
                    self.control = control;
                }
            }
            // The form has no upscaling, so the picture is only taken as a starting point.
            Task::Upscale => {
                self.purpose = Use::Change;
                self.strength = DEFAULT_STRENGTH;
                self.size_of_picture = true;
                steps = Some(DEFAULT_STEPS);
            }
        }

        let row = |lora: &LoraUse| LoraRow {
            file: lora.file.clone(),
            strength: to_hundredths(lora.strength),
            on: true,
        };
        self.loras = job.spec.loras.iter().map(row).collect();
        self.images = 1;
        self.seed = made.seed().to_string();
        self.seed_locked = true;

        match (self.chosen.engine(), steps) {
            (Engine::ZImage, Some(steps)) => {
                self.steps = steps;
                self.advanced |= steps != DEFAULT_STEPS;
            }
            (Engine::Flux, Some(steps)) => {
                self.flux_steps = steps;
                self.advanced |= steps != DEFAULT_FLUX_STEPS;
            }
            (Engine::Sdxl, steps) => {
                let default = Sdxl::default();
                let negative = made.text("negative").unwrap_or_default();
                let added = preset.map_or("", |preset| &preset.negative);
                let own = negative.strip_suffix(added).unwrap_or(negative);
                self.sdxl = Sdxl {
                    steps: steps.unwrap_or(default.steps),
                    cfg: made.number("cfg").unwrap_or(default.cfg),
                    sampler: made.text("sampler").map_or(default.sampler, str::to_owned),
                    scheduler: made.text("scheduler").map_or(default.scheduler, str::to_owned),
                    negative: own.trim_end_matches([' ', ',']).to_owned(),
                };
                self.advanced |= self.sdxl != Sdxl::default();
            }
            _ => {}
        }
        self.shown = self.shown_without_mask();
    }

    pub fn mask_loaded(&mut self, file: &str, image: Option<&GrayImage>) {
        if self.mask_file.as_deref() != Some(file) {
            return;
        }
        self.mask_file = None;
        let untouched = self.mask.as_ref().is_none_or(|mask| mask.revision == 0);
        if let Some(image) = image.filter(|_| untouched && self.is_repainting()) {
            let mut mask = Mask::new(image.dimensions());
            mask.restore(image);
            mask.saved = Some(file.into());
            self.mask = Some(mask);
        }
    }

    /// The mask was written to `file`, unless it has changed in the meantime.
    pub fn mask_saved(&mut self, revision: u64, file: PathBuf) {
        if let Some(mask) = self.mask.as_mut().filter(|mask| mask.revision == revision) {
            mask.saved = Some(file);
        }
    }
}

/// What a model is usually wanted for when there is a starting picture.
fn first_use(base: &Base) -> Use {
    if base.supports(Use::Change) { Use::Change } else { Use::Edit }
}

fn clamp(value: f64, range: std::ops::RangeInclusive<f64>) -> f64 {
    value.clamp(*range.start(), *range.end())
}

fn round(value: f64, parts: f64) -> f64 {
    (value * parts).round() / parts
}

fn to_hundredths(strength: f32) -> i32 {
    let value = if strength.is_finite() { (strength * 100.0).round() as i32 } else { 100 };
    value.clamp(*LORA_STRENGTH.start(), *LORA_STRENGTH.end())
}

/// Z-Image hardly reacts to low values and strongly to high ones. This spreads its useful range
/// over the slider.
pub fn engine_strength(slider: f64, engine: Engine) -> f64 {
    match engine {
        Engine::Sdxl => round(slider, 10_000.0),
        _ => round(1.0 - (1.0 - slider).powi(2), 10_000.0),
    }
}

/// The opposite of [`engine_strength`].
fn slider_strength(strength: f64, engine: Engine) -> f64 {
    match engine {
        Engine::Sdxl => strength,
        _ => 1.0 - (1.0 - strength.clamp(0.0, 1.0)).sqrt(),
    }
}

fn join(own: &str, added: &str) -> String {
    match (own.trim(), added) {
        ("", added) => added.to_owned(),
        (own, "") => own.to_owned(),
        (own, added) => format!("{}, {added}", own.trim_end_matches([' ', ','])),
    }
}

pub fn title(prompt: &str) -> String {
    const LENGTH: usize = 80;
    let line = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(LENGTH) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

/// Up to ten digits: enough variety and still easy to read and note down.
pub fn random_seed() -> i64 {
    i64::from(RandomState::new().hash_one(0) as u32)
}
