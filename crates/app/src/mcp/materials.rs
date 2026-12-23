//! Materials, and building pieces that are covered with them.

use std::sync::Arc;

use lp_core::material::{FINISH, PIECES, STEEPEST, WALKABLE};
use lp_core::{Job, JobId};

use super::answer::{Answer, word};
use super::objects::{destination, typed};
use super::params::{MakeBuildingPieces, MakeMaterial, Resolution};
use super::pictures::{answer, check};
use super::shop::{Shop, Told};
use super::work::{Caller, Maker, Settings, Stop, Works};
use crate::format::plain;
use crate::state::made;
use crate::state::materials::finish::{Finish, GLOSS, Message as Set, RELIEF};
use crate::state::materials::item::{Item, Kind};
use crate::state::materials::kit::{Kit, Message as Build};
use crate::state::materials::texture::{From, Message as Paint, Texture, Way};

fn filled(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

pub async fn material(shop: &Arc<Shop>, params: MakeMaterial, caller: &Caller) -> Told<Answer> {
    check("relief", params.relief, &RELIEF)?;
    check("gloss", params.gloss, &GLOSS)?;
    let stock = shop.stock().await?;
    let photo = match &params.picture {
        Some(picture) => Some(shop.picture(picture).await?),
        None if params.keep_photo => {
            return Err("`keep_photo` only works together with `picture`.".into());
        }
        None => None,
    };
    let kind = params.surface.value();
    let detail = params.resolution.unwrap_or(Resolution::Single).value();
    let texture = {
        let mut form = Texture { photo, ..Texture::default() };
        form.set_words(&params.description);
        form.update(Paint::Kind(kind));
        form.update(Paint::Sideways(params.only_sideways));
        form.update(Paint::Images(1));
        if form.photo.is_some() {
            form.update(Paint::From(From::Photo));
            form.update(Paint::Way(if params.keep_photo { Way::Repair } else { Way::Paint }));
        }
        if form.blocked().is_some() {
            return Err("Say in `description` what the surface is made of.".into());
        }
        shop.need_engine(&[form.workflow(), detail.workflow()], &stock)?;
        form.specs().remove(0)
    };
    shop.need_tools(&stock)?;

    let title = filled(params.name.as_deref()).map_or(texture.title.clone(), |n| plain(n, 60));
    let mut finish = Finish::usual(kind, &title);
    let changes = [
        params.size_metres.map(|size| Set::Size(typed(size))),
        params.relief.map(Set::Relief),
        params.gloss.map(Set::Gloss),
        params.metal.map(|metal| Set::Metal(metal.value())),
    ];
    changes.into_iter().flatten().for_each(|change| finish.update(change));
    if finish.metres().is_none() {
        return Err("`size_metres` has to be between 0.01 and 100.".into());
    }
    let to = match params.folder.as_deref() {
        None => None,
        folder => {
            let place = (folder, params.engine, params.replace);
            Some(destination(shop, place, FINISH, &finish.file_name())?)
        }
    };

    let steps = 3 + usize::from(to.is_some());
    let name = title.clone();
    let run = |maker: Maker| async move {
        let mut texture = texture;
        texture.title.clone_from(&title);
        let (words, preset) = (texture.written_prompt.clone(), texture.preset.clone());
        let spec = |workflow: &str, params: Option<Settings>| {
            let params = params.ok_or_else(|| Stop::Failed("A file is missing.".into()))?;
            Ok::<_, Stop>(made::step(workflow, &title, params, words.clone(), preset.clone()))
        };
        let texture = maker.make("Make the texture", texture).await?;
        let maps = spec(detail.workflow(), detail.params(&texture))?;
        let maps = maker.make("Find relief and gloss", maps).await?;
        let material = spec(FINISH, finish.params(&maps))?;
        let material = maker.make("Save the material", material).await?;
        if let Some(to) = to {
            maker.export(&material, &to).await?;
        }
        maker.suggest(
            "Judge the `material` with `look`. Its id works in `export_asset` and in \
             `make_building_pieces`.",
        );
        Ok(())
    };
    let work = Works::start(shop, caller, &name, steps, run)?;
    answer(shop, &work, params.wait_seconds, caller).await
}

async fn cover(shop: &Shop, id: JobId) -> Told<Job> {
    let job = shop.result(id).await?;
    if Item::of(&job).is_some_and(|item| item.kind == Kind::Material) {
        return Ok(job);
    }
    let is = word(&job).unwrap_or("something else");
    Err(format!("Result {id} is a `{is}`, but a `material` is needed. `make_material` makes one."))
}

pub async fn pieces(shop: &Arc<Shop>, params: MakeBuildingPieces, caller: &Caller) -> Told<Answer> {
    shop.need_tools(&shop.stock().await?)?;
    let walls = cover(shop, params.walls).await?;
    let floors = match params.floors {
        Some(id) => Some(cover(shop, id).await?),
        None => None,
    };
    let title = filled(params.name.as_deref()).map_or(walls.spec.title.clone(), |n| plain(n, 60));
    let mut kit = Kit::default();
    let changes = [
        Some(Build::Name(title.clone())),
        params.grid_metres.map(|grid| Build::Grid(typed(grid))),
        params.height_metres.map(|height| Build::Height(typed(height))),
        params.thickness_metres.map(|thickness| Build::Thickness(typed(thickness))),
        params.pivot.map(|pivot| Build::Pivot(pivot.value())),
    ];
    changes.into_iter().flatten().for_each(|change| kit.update(change));
    if let Some(wanted) = &params.pieces {
        kit.update(Build::AllPieces(false));
        for piece in wanted.iter().map(|piece| piece.value()) {
            // Twice would take it away again.
            if !kit.pieces.contains(&piece) {
                kit.update(Build::Toggle(piece));
            }
        }
    }
    let slope = checked(&kit)?;
    let settings = kit.params(&walls, floors.as_ref());
    let settings = settings.ok_or("A file of the material is missing. Make it again.")?;
    let to = match params.folder.as_deref() {
        None => None,
        folder => {
            let place = (folder, params.engine, params.replace);
            Some(destination(shop, place, PIECES, &kit.file_name())?)
        }
    };
    let spec = made::step(PIECES, &title, settings, None, None);
    let steps = 1 + usize::from(to.is_some());
    let run = |maker: Maker| async move {
        if slope > WALKABLE {
            maker.warn(format!(
                "Stairs and ramps rise by {slope:.0} degrees. Characters in most game engines \
                 only walk up {WALKABLE}. A larger grid makes them flatter."
            ));
        }
        let built = maker.make("Build the pieces", spec).await?;
        if let Some(to) = to {
            maker.export(&built, &to).await?;
        }
        maker.suggest("Judge them with `look`, then use `export_asset`.");
        Ok(())
    };
    let work = Works::start(shop, caller, &title, steps, run)?;
    answer(shop, &work, params.wait_seconds, caller).await
}

/// Returns the steepest way up in degrees, 0 if there is none.
fn checked(kit: &Kit) -> Told<f64> {
    let Some(grid) = kit.grid() else {
        return Err("`grid_metres` has to be between 0.5 and 20.".into());
    };
    if kit.height().is_none() {
        return Err("`height_metres` has to be between 1 and 20.".into());
    }
    if kit.thickness().is_none() {
        return Err("`thickness_metres` has to be between 0.02 and 2, and at most half of the \
                    grid and of the height."
            .into());
    }
    if kit.pieces.is_empty() {
        return Err("`pieces` is empty. Name at least one, or leave it out for all.".into());
    }
    let slope = kit.slope(grid).unwrap_or(0.0);
    if slope > STEEPEST {
        return Err("Stairs and ramps would be too steep. Use a larger `grid_metres`, or leave \
                    `stairs` and `ramp` out of `pieces`."
            .into());
    }
    Ok(slope)
}
