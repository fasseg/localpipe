//! 3D models: from words or a picture to files that a game engine can use.

use std::sync::Arc;

use lp_core::asset::{PREPARE, file_name};
use lp_core::movement::USUAL;
use lp_core::rig::RIG;
use lp_core::{ExportProfile, Job, JobSpec, Movement};

use super::answer::{Answer, word};
use super::params::{
    AddSkeleton, Bend, Engine, ExportAsset, Make3dModel, MakeGameAsset, Picture, PrepareModel,
    Quality, Sculptor,
};
use super::pictures::{Wish, answer, check};
use super::shop::{Shop, Told, slowly};
use super::work::{Caller, Destination, Files, Maker, Settings, Stop, Works, exists};
use crate::effects;
use crate::state::actions;
use crate::state::made::{self, What, file_of, what};
use crate::state::materials::item::{Item, Kind as Material};
use crate::state::studio::asset::{Asset, CUT_OUT};
use crate::state::studio::prepare::{Kind, LEVELS, Message as Set, PIECES, Prepare, TILT};
use crate::state::studio::shape::{Message as Mould, Shape};
use crate::state::studio::skeleton::Skeleton;
use crate::state::studio::{Seen, Unsuitable};

/// What the thing is, for every job on the way.
#[derive(Clone)]
struct Object {
    title: String,
    words: Option<String>,
    kind: Kind,
}

impl Object {
    fn spec(&self, workflow: &str, params: Option<Settings>) -> Result<JobSpec, Stop> {
        let params = params.ok_or_else(|| {
            Stop::Failed("The settings do not fit together. Use other numbers.".into())
        })?;
        let preset = Some(self.kind.preset().to_owned());
        Ok(made::step(workflow, &self.title, params, self.words.clone(), preset))
    }
}

/// Where the way to a 3D model begins.
enum Start {
    Words(JobSpec),
    /// Has a background.
    Picture(JobSpec),
    /// File of a picture without a background, relative to the library.
    CutOut(String),
}

impl Start {
    /// Before the 3D model.
    fn steps(&self) -> usize {
        match self {
            Self::Words(_) => 2,
            Self::Picture(_) => 1,
            Self::CutOut(_) => 0,
        }
    }

    fn workflows(&self) -> Vec<&str> {
        match self {
            Self::Words(spec) => vec![&spec.workflow, CUT_OUT],
            Self::Picture(_) => vec![CUT_OUT],
            Self::CutOut(_) => Vec::new(),
        }
    }
}

/// What `make_game_asset` and `make_3d_model` have in common.
struct Wanted<'a> {
    description: Option<&'a str>,
    picture: Option<&'a Picture>,
    kind: Option<Kind>,
    name: Option<&'a str>,
    quality: Option<Quality>,
    sculptor: Option<Sculptor>,
    picture_model: Option<&'a str>,
}

struct Plan {
    object: Object,
    start: Start,
    shape: Shape,
    warnings: Vec<&'static str>,
}

fn filled(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

impl Wanted<'_> {
    /// Checks everything that can be checked before the first job.
    async fn plan(self, shop: &Shop) -> Told<Plan> {
        let stock = shop.stock().await?;
        let words = filled(self.description);
        let mut warnings = Vec::new();
        let (mut object, start) = match (self.picture, words) {
            (None, None) => {
                return Err("Give a `description` of the object, or a `picture` of it.".into());
            }
            (None, Some(words)) => {
                let kind = self.kind.unwrap_or_default();
                let base = match self.picture_model {
                    Some(model) => shop.base(model, &stock)?,
                    None => shop.usual_base(&stock),
                };
                let wish = Wish::new(words, Some(kind.preset()), base);
                let spec = wish.specs(shop, &stock)?.remove(0);
                let title = spec.title.clone();
                (Object { title, words: Some(words.into()), kind }, Start::Words(spec))
            }
            (Some(picture), words) => {
                let (mut object, start, seen) = from_picture(shop, picture).await?;
                warnings.extend(judge(seen)?);
                object.kind = self.kind.unwrap_or(object.kind);
                object.words = words.map(str::to_owned).or(object.words);
                (object, start)
            }
        };
        if let Some(name) = filled(self.name) {
            object.title = crate::format::plain(name, 60);
        }
        let mut shape = Shape::default();
        shape.set_quality(self.quality.unwrap_or(Quality::Standard).value());
        if let Some(sculptor) = self.sculptor {
            shape.update(Mould::Sculptor(sculptor.value()));
        }
        let workflows: Vec<&str> =
            start.workflows().into_iter().chain([shape.workflow()]).collect();
        shop.need_engine(&workflows, &stock)?;
        Ok(Plan { object, start, shape, warnings })
    }
}

async fn from_picture(shop: &Shop, picture: &Picture) -> Told<(Object, Start, Seen)> {
    let inspect = |file: String| {
        let path = shop.paths.library().join(file);
        async move {
            let seen = slowly(move || effects::model::inspect(&path)).await?;
            seen.ok_or_else(|| "The file of this picture is missing or damaged.".to_owned())
        }
    };
    if let Picture::File(path) = picture {
        let (file, paths) = (shop.folders.file(path)?, shop.paths.clone());
        let (title, source) = slowly(move || effects::import::object(&file, &paths)).await??;
        let object = Object { title, words: None, kind: Kind::default() };
        let seen = inspect(source.path.clone()).await?;
        if seen.transparent {
            return Ok((object, Start::CutOut(source.path), seen));
        }
        let image = lp_core::ParamValue::Text(source.path);
        let spec = made::step(CUT_OUT, "", [("image".to_owned(), image)].into(), None, None);
        return Ok((object, Start::Picture(spec), seen));
    }
    let Picture::Result(id) = picture else { unreachable!("the other kind is handled above") };
    let job = shop.result(*id).await?;
    let object = Object {
        title: job.spec.title.clone(),
        words: job.spec.written_prompt.clone(),
        kind: Kind::of_preset(job.spec.preset.as_deref()).unwrap_or_default(),
    };
    let file = file_of(&job).map(|file| file.to_string_lossy().into_owned()).unwrap_or_default();
    match what(&job) {
        Some(What::Picture) => {
            let spec = actions::remove_background(&job);
            let spec = spec.ok_or("The file of this picture is missing.")?;
            let seen = inspect(file).await?;
            Ok((object, Start::Picture(spec), seen))
        }
        Some(What::CutOut) => {
            let seen = inspect(file.clone()).await?;
            Ok((object, Start::CutOut(file), seen))
        }
        _ => Err(format!(
            "Result {id} is a {}, but a picture is needed here. Use `prepare_model` for a 3D \
             model.",
            word(&job).unwrap_or("something else")
        )),
    }
}

/// Whether a 3D model can come from this picture, and what will not be good about it.
fn judge(seen: Seen) -> Told<Option<&'static str>> {
    if seen.empty {
        return Err(NOTHING_LEFT.into());
    }
    match seen.problem() {
        Some(Unsuitable::Tiny) => {
            Err("This picture is far too small. Use one with at least 1024 pixels on each side."
                .into())
        }
        Some(Unsuitable::Small) => Ok(Some(
            "The picture is small, so the colours of the model get blurred. At least 1024 pixels \
             on each side are better.",
        )),
        Some(Unsuitable::Long) => Ok(Some(
            "The picture is very long and narrow. A single object in a nearly square picture \
             works best.",
        )),
        None => Ok((seen.transparent && seen.cut_off).then_some(CUT_OFF)),
    }
}

const NOTHING_LEFT: &str = "Nothing is left without the background, because the object could not \
                            be told from it. Use a picture of one object on a plain background in \
                            another colour.";
const CUT_OFF: &str = "The object touches the edge of the picture, so the model is cut off flat \
                       there. If that is wrong, use a picture that shows all of it.";

impl Plan {
    /// Up to the 3D model.
    async fn sculpt(self, maker: &Maker) -> Result<Job, Stop> {
        for warning in self.warnings {
            maker.warn(warning);
        }
        let object = &self.object;
        let spec = match self.start {
            Start::CutOut(file) => {
                let spec = object.spec(self.shape.workflow(), self.shape.params(&file))?;
                return maker.make("Make the 3D model", spec).await;
            }
            Start::Words(mut spec) => {
                spec.title.clone_from(&object.title);
                let picture = maker.make("Make the picture", spec).await?;
                let spec = actions::remove_background(&picture);
                spec.ok_or_else(|| Stop::Failed("The file of the picture is missing.".into()))?
            }
            Start::Picture(spec) => spec,
        };
        let params = Some(spec.params);
        let cut_out = maker.make("Remove the background", object.spec(CUT_OUT, params)?).await?;
        let file = path_of(&cut_out);
        let path = maker.shop.paths.library().join(&file);
        let seen = slowly(move || effects::model::inspect(&path)).await?;
        match seen {
            Some(seen) if seen.empty => return Err(Stop::Failed(NOTHING_LEFT.into())),
            Some(seen) if seen.cut_off => maker.warn(CUT_OFF),
            _ => {}
        }
        let spec = object.spec(self.shape.workflow(), self.shape.params(&file))?;
        maker.make("Make the 3D model", spec).await
    }
}

fn path_of(job: &Job) -> String {
    file_of(job).map(|file| file.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A number as it is typed into a field. Fields ignore signs, so those have to be caught.
pub fn typed(number: f64) -> String {
    if number > 0.0 { number.to_string() } else { "0".into() }
}

fn checked(form: &Prepare) -> Told<()> {
    if form.metres().is_none() {
        return Err("`size_metres` has to be between 0.001 and 1000.".into());
    }
    if form.grid().is_none() {
        return Err("`grid_metres` has to be between 0.01 and 100, or 0 for no grid.".into());
    }
    if form.triangle_limit().is_none() {
        return Err("`triangles` has to be between 48 and 5000000.".into());
    }
    Ok(())
}

fn few_triangles(form: &Prepare, maker: &Maker) {
    if form.has_few_triangles() {
        maker.warn("Most objects lose their shape with fewer than 1000 triangles.");
    }
}

/// Keeps a number too large for the field from losing its last digits.
fn triangles(count: u32) -> Set {
    Set::Triangles(count.min(9_999_999).to_string())
}

/// `workflow` and `name` decide what the new folder is called.
pub fn destination(
    shop: &Shop,
    (folder, engine, replace): (Option<&str>, Option<Engine>, bool),
    workflow: &str,
    name: &str,
) -> Told<Destination> {
    let profile = engine.map(|engine| engine.value()).or(shop.folders.engine());
    let profile = profile.unwrap_or(ExportProfile::Blender);
    let usual = if profile == ExportProfile::Unity { "Assets" } else { "assets" };
    let folder = shop.folders.target(filled(folder).unwrap_or(usual))?;
    let target = shop.folders.inside(&folder, &profile.folder(workflow, name))?;
    let is_used = std::fs::read_dir(&target).is_ok_and(|mut files| files.next().is_some());
    if is_used && !replace {
        return Err(exists(&target));
    }
    Ok(Destination { profile, folder, movements: Vec::new(), replace })
}

/// What a character can do in the game. `given` is what the agent has asked for.
fn movements(given: Option<Vec<String>>, is_character: bool) -> Told<Vec<String>> {
    match given {
        Some(ids) if !is_character && !ids.is_empty() => {
            Err("Only a `character` can have `movements`.".into())
        }
        Some(ids) => ids.iter().map(|id| Ok(movement(id)?.id.clone())).collect(),
        None if is_character => Ok(USUAL.map(Into::into).into()),
        None => Ok(Vec::new()),
    }
}

pub fn movement(id: &str) -> Told<&'static Movement> {
    let id = id.trim();
    Movement::find(id).ok_or_else(|| {
        let ids: Vec<&str> = Movement::all().iter().map(|movement| movement.id.as_str()).collect();
        format!("There is no movement {id:?}. There are: {}.", ids.join(", "))
    })
}

pub async fn game_asset(shop: &Arc<Shop>, params: MakeGameAsset, caller: &Caller) -> Told<Answer> {
    check("levels", params.levels, &LEVELS)?;
    let wanted = Wanted {
        description: params.description.as_deref(),
        picture: params.picture.as_ref(),
        kind: params.kind.map(|kind| kind.value()),
        name: params.name.as_deref(),
        quality: params.quality,
        sculptor: params.model,
        picture_model: params.picture_model.as_deref(),
    };
    let mut plan = wanted.plan(shop).await?;
    shop.need_tools(&shop.stock().await?)?;
    let kind = plan.object.kind;

    let mut form = Prepare::usual(kind, &plan.object.title);
    let changes = [
        params.size_metres.map(|size| Set::Size(typed(size))),
        params.measure.map(|axis| Set::Axis(axis.value())),
        params.triangles.map(triangles),
        params.levels.map(Set::Levels),
        params.collision.map(|collision| Set::Collision(collision.value())),
    ];
    changes.into_iter().flatten().for_each(|change| form.update(change));
    checked(&form)?;
    // The model has to have at least as many triangles as are wanted from it.
    if let Some(count) = form.triangle_limit().filter(|count| *count > plan.shape.faces) {
        plan.shape.update(Mould::Faces(count));
    }
    let is_character = kind == Kind::Character;
    let last = if is_character { RIG } else { PREPARE };
    let place = (params.folder.as_deref(), params.engine, params.replace);
    let mut to = destination(shop, place, last, &form.file_name())?;
    to.movements = movements(params.movements, is_character)?;

    let (title, object) = (plan.object.title.clone(), plan.object.clone());
    let steps = plan.start.steps() + 3 + usize::from(is_character);
    let run = |maker: Maker| async move {
        few_triangles(&form, &maker);
        let model = plan.sculpt(&maker).await?;
        let spec = object.spec(PREPARE, form.params(&path_of(&model)))?;
        let mut asset = maker.make("Make it ready for games", spec).await?;
        if is_character {
            asset = skeleton(&maker, &object, &asset, None).await?;
        }
        maker.export(&asset, &to).await?;
        maker.suggest(
            "The files are in the project. Judge it from all sides with `look`. If it leans, \
             faces the wrong way or has the wrong size, use `prepare_model` with the id of the \
             `prepared_model`, then `export_asset` with `replace`: true. If the shape is wrong, \
             describe the object more clearly and make it again.",
        );
        Ok(())
    };
    let work = Works::start(shop, caller, &title, steps, run)?;
    answer(shop, &work, params.wait_seconds, caller).await
}

pub async fn model(shop: &Arc<Shop>, params: Make3dModel, caller: &Caller) -> Told<Answer> {
    let wanted = Wanted {
        description: params.description.as_deref(),
        picture: params.picture.as_ref(),
        kind: params.kind.map(|kind| kind.value()),
        name: params.name.as_deref(),
        quality: params.quality,
        sculptor: params.model,
        picture_model: params.picture_model.as_deref(),
    };
    let plan = wanted.plan(shop).await?;
    let title = plan.object.title.clone();
    let steps = plan.start.steps() + 1;
    let run = |maker: Maker| async move {
        plan.sculpt(&maker).await?;
        maker.suggest(
            "Judge it with `look`, then call `prepare_model` with the id of the `model`. A game \
             engine cannot use it before that.",
        );
        Ok(())
    };
    let work = Works::start(shop, caller, &title, steps, run)?;
    answer(shop, &work, params.wait_seconds, caller).await
}

pub async fn prepare(shop: &Arc<Shop>, params: PrepareModel, caller: &Caller) -> Told<Answer> {
    check("tilt", params.tilt, &(-TILT..=TILT))?;
    check("levels", params.levels, &LEVELS)?;
    check("collision_pieces", params.collision_pieces, &PIECES)?;
    shop.need_tools(&shop.stock().await?)?;
    let job = shop.result(params.model).await?;
    let kind = Kind::of_preset(job.spec.preset.as_deref()).unwrap_or_default();
    let mut object =
        Object { title: job.spec.title.clone(), words: job.spec.written_prompt.clone(), kind };
    let (file, mut form) = match (what(&job), Asset::of(&job)) {
        (Some(What::Model), _) => (path_of(&job), Prepare::usual(kind, &object.title)),
        (Some(What::Ready), Some(asset)) => (asset.input().to_owned(), Prepare::from_job(&job)),
        (Some(What::Rigged), _) => {
            return Err(format!(
                "Result {} has a skeleton already. Give the id of the `prepared_model` it was \
                 made from, then use `add_skeleton` again.",
                job.id
            ));
        }
        _ => return Err(wrong(&job, "a `model` or `prepared_model`")),
    };
    if !shop.paths.library().join(&file).is_file() {
        return Err("The `model` that this was made from was deleted. Make a new one.".into());
    }
    if let Some(name) = filled(params.name.as_deref()) {
        object.title = crate::format::plain(name, 60);
        form.update(Set::Name(file_name(name)));
    }
    let changes = [
        params.size_metres.map(|size| Set::Size(typed(size))),
        params.measure.map(|axis| Set::Axis(axis.value())),
        params.tilt.map(Set::Tilt),
        params.turn.map(Set::Turn),
        params.pivot.map(|pivot| Set::Pivot(pivot.value())),
        params
            .grid_metres
            .map(|grid| Set::Grid(if grid == 0.0 { String::new() } else { typed(grid) })),
        params.triangles.map(triangles),
        params.levels.map(Set::Levels),
        params.collision.map(|collision| Set::Collision(collision.value())),
        params.collision_pieces.map(Set::Pieces),
    ];
    changes.into_iter().flatten().for_each(|change| form.update(change));
    checked(&form)?;
    let title = object.title.clone();
    let run = |maker: Maker| async move {
        few_triangles(&form, &maker);
        let spec = object.spec(PREPARE, form.params(&file))?;
        maker.make("Make it ready for games", spec).await?;
        maker.suggest(match kind {
            Kind::Character => "Go on with `add_skeleton`, or with `export_asset`.",
            _ => "Judge it with `look`, then use `export_asset`.",
        });
        Ok(())
    };
    let work = Works::start(shop, caller, &title, 1, run)?;
    answer(shop, &work, params.wait_seconds, caller).await
}

fn wrong(job: &Job, needed: &str) -> String {
    let is = word(job).unwrap_or("something else");
    format!("Result {} is a `{is}`, but {needed} is needed here.", job.id)
}

async fn skeleton(
    maker: &Maker,
    object: &Object,
    ready: &Job,
    bend: Option<Bend>,
) -> Result<Job, Stop> {
    let file = path_of(ready);
    let path = maker.shop.paths.library().join(&file);
    let guess = slowly(move || Ok::<_, String>(effects::model::load(&path)?.guess_joints()));
    let Some(guess) = guess.await?? else {
        return Err(Stop::Failed(
            "The model has no volume, so it cannot get a skeleton. Make it again from another \
             picture."
                .into(),
        ));
    };
    if !guess.sure {
        maker.warn(
            "localpipe is not sure where the joints are. Look at the character in the poses \
             `squat` and `arms_up`. Only the user can move joints, on the 3D page of localpipe. A \
             picture in a T-pose with arms and legs apart works best.",
        );
    }
    let mut form = Skeleton::default();
    form.found(file.clone(), guess);
    if let Some(bend) = bend {
        form.bend = bend.value();
    }
    let name = Prepare::from_job(ready).name;
    maker.make("Add the skeleton", object.spec(RIG, form.params(&file, &name))?).await
}

pub async fn add_skeleton(shop: &Arc<Shop>, params: AddSkeleton, caller: &Caller) -> Told<Answer> {
    shop.need_tools(&shop.stock().await?)?;
    let job = shop.result(params.model).await?;
    if what(&job) != Some(What::Ready) {
        return Err(wrong(&job, "a `prepared_model`"));
    }
    let object = Object {
        title: job.spec.title.clone(),
        words: job.spec.written_prompt.clone(),
        kind: Kind::Character,
    };
    let title = object.title.clone();
    let run = |maker: Maker| async move {
        skeleton(&maker, &object, &job, params.bend).await?;
        maker.suggest(
            "Judge it with `look` in the poses `squat` and `arms_up` and in the movement `walk`, \
             then use `export_asset`, which takes the `movements` that the game needs.",
        );
        Ok(())
    };
    let work = Works::start(shop, caller, &title, 1, run)?;
    answer(shop, &work, params.wait_seconds, caller).await
}

pub async fn export(shop: &Arc<Shop>, params: ExportAsset) -> Told<Answer> {
    let job = shop.result(params.result).await?;
    let is_texture = Item::of(&job).is_some_and(|item| item.kind == Material::Texture);
    if is_texture || matches!(what(&job), Some(What::Picture | What::CutOut)) {
        return copy_picture(shop, &job, &params).await;
    }
    let is_ready = matches!(what(&job), Some(What::Ready | What::Rigged))
        || Item::of(&job).is_some_and(|i| matches!(i.kind, Material::Material | Material::Pieces));
    if !is_ready {
        let step = if what(&job) == Some(What::Model) { "prepare_model" } else { "make_material" };
        return Err(format!(
            "Result {} is a `{}`, which game engines cannot use yet. Use `{step}` first.",
            job.id,
            word(&job).unwrap_or("result")
        ));
    }
    shop.need_tools(&shop.stock().await?)?;
    let name = made::text(&job, "name").unwrap_or("model");
    let place = (params.folder.as_deref(), params.engine, params.replace);
    let mut to = destination(shop, place, &job.spec.workflow, name)?;
    to.movements = movements(params.movements, what(&job) == Some(What::Rigged))?;
    Ok(Answer::new(&to.export(shop, job.id).await?))
}

async fn copy_picture(shop: &Shop, job: &Job, params: &ExportAsset) -> Told<Answer> {
    let folder = shop.folders.target(filled(params.folder.as_deref()).unwrap_or("assets"))?;
    let name = file_name(filled(params.name.as_deref()).unwrap_or(&job.spec.title));
    let target = shop.folders.inside(&folder, &format!("{name}.png"))?;
    if target.exists() && !params.replace {
        return Err(exists(&target));
    }
    let from = shop.paths.library().join(path_of(job));
    let to = target.clone();
    let copied = slowly(move || {
        std::fs::create_dir_all(to.parent().unwrap_or(&to))?;
        std::fs::copy(from, to)
    });
    copied.await?.map_err(|error| {
        format!("The picture could not be written to {}: {error}.", target.display())
    })?;
    Ok(Answer::new(&Files { folder, files: vec![target] }))
}
