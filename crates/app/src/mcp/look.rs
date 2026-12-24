//! Pictures of results, so that agents can judge what they have made.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageReader, Rgb, RgbImage, RgbaImage};
use lp_core::material::output;
use lp_core::movement::Act;
use lp_core::{Job, Movement, ProjectPaths};
use lp_viewport::{Camera, Model, Shading, View};

use super::answer::{Answer, Entry, Shown};
use super::objects::movement;
use super::params;
use super::shop::{Shop, Told, slowly};
use crate::effects;
use crate::state::made::{What, cover_file, file_of, what};
use crate::state::materials::item::{Item, Kind, Surface};
use crate::state::materials::kit::{ALL_PIECES, SAMPLE};

/// Longest side of a picture that is looked at on its own.
const LARGE: u32 = 1024;
/// Of one drawing, and of one of several.
const DRAWING: u32 = 768;
const SMALL_DRAWING: u32 = 512;
/// Of the preview that comes with a finished work.
const PREVIEW: u32 = 768;
const MOST_SIDES: usize = 6;
const QUALITY: u8 = 88;
/// Behind drawings, so that dark and light things can be seen.
const PLAIN: u32 = 205;
/// Of one of the six moments of a movement.
const MOMENT: u32 = LARGE / 3;
const NO_DRIVER: &str = "3D models cannot be drawn here, because no graphics driver answers. \
                         Everything else works. Ask the user to look at it in localpipe.";

pub async fn show(shop: &Arc<Shop>, params: params::Look) -> Told<Answer> {
    if params.sides.len() > MOST_SIDES {
        return Err(format!("`sides` takes at most {MOST_SIDES} sides in one call."));
    }
    let job = shop.result(params.result).await?;
    if (params.pose.is_some() || params.movement.is_some()) && what(&job) != Some(What::Rigged) {
        return Err("Only a `character` can take a pose or move. `add_skeleton` makes one.".into());
    }
    if params.pose.is_some() && params.movement.is_some() {
        return Err("Give a `pose` or a `movement`, not both.".into());
    }
    params.movement.as_deref().map(movement).transpose()?;
    let library = shop.paths.library();
    let entry = Entry::of(&job, &library).ok_or("There is nothing to see in this result.")?;
    let (entry, pictures) = slowly(move || {
        let pictures = pictures(&job, &library, &params)?;
        Ok::<_, String>((entry.measured(), pictures))
    })
    .await??;
    Ok(Answer { pictures, ..Answer::new(&entry) })
}

fn pictures(job: &Job, library: &Path, params: &params::Look) -> Told<Vec<Shown>> {
    let file = library.join(file_of(job).unwrap_or(Path::new("")));
    if let Some(item) = Item::of(job) {
        return match item.kind {
            Kind::Texture => Ok(vec![
                shown("The texture", open(&file)?, DRAWING)?,
                shown("Repeated, to judge the edges", repeated(&file, &item)?, DRAWING)?,
            ]),
            Kind::Maps | Kind::Material => {
                let surface = Surface::of(job, library).ok_or(MISSING)?;
                let model = Model::material(&surface.files(), 1.0).map_err(|_| MISSING)?;
                let ball = draw(&model, Camera::default(), View::default(), DRAWING)?;
                Ok(vec![
                    shown("On a ball 1 m wide", ball, DRAWING)?,
                    shown("Repeated", repeated(&surface.base_color, &item)?, DRAWING)?,
                ])
            }
            Kind::Pieces => {
                let mut all = Vec::new();
                for (label, name) in
                    [("A small building made of the pieces", SAMPLE), ("All pieces", ALL_PIECES)]
                {
                    let model =
                        effects::model::load(&library.join(output(job, name).ok_or(MISSING)?))?;
                    all.extend(sides(&model, params, label)?);
                }
                Ok(all)
            }
        };
    }
    match what(job) {
        Some(What::Picture) => Ok(vec![shown("The picture", open(&file)?, LARGE)?]),
        Some(What::CutOut) => {
            Ok(vec![shown("Checks are where nothing is left", open(&file)?, LARGE)?])
        }
        _ => sides(&effects::model::load(&file)?, params, "The 3D model"),
    }
}

const MISSING: &str = "A file of this result is missing or damaged. Make it again.";

fn repeated(file: &Path, item: &Item<'_>) -> Told<DynamicImage> {
    effects::surface::repeated(file, item.is_sideways()).map_err(|_| MISSING.into())
}

fn sides(model: &Model, params: &params::Look, label: &str) -> Told<Vec<Shown>> {
    let usual = [params::View::Corner];
    let wanted = if params.sides.is_empty() { &usual } else { params.sides.as_slice() };
    let size = if wanted.len() > 1 { SMALL_DRAWING } else { DRAWING };
    let pose = params.pose.map(|pose| pose.value().into());
    let movement = params.movement.as_deref().map(movement).transpose()?;
    let act = movement.map(Act::from).or(pose).unwrap_or_default();
    let view = View {
        shading: if params.grey { Shading::Clay } else { Shading::Lit },
        level: params.level,
        collision: params.collision,
        act,
        ..View::default()
    };
    let longest = if wanted.len() > 1 { DRAWING } else { LARGE };
    let camera =
        if act.is_rest() { Camera::default() } else { Camera::default().fitted_for_poses() };
    let draw = |side: &params::View| {
        let camera = camera.looking_from(side.value());
        let from = format!("{side:?}").to_lowercase();
        if let Some(movement) = movement {
            let drawing =
                moments(movement, |time| draw(model, camera, View { time, ..view }, MOMENT))?;
            return shown(&format!("The movement, seen from: {from}"), drawing, longest);
        }
        let drawing = draw(model, camera, view, size)?;
        shown(&format!("{label}, seen from: {from}"), drawing, size)
    };
    wanted.iter().map(draw).collect()
}

/// Six moments of a movement in one picture, from its beginning to its end.
fn moments(movement: &Movement, draw: impl Fn(f32) -> Told<DynamicImage>) -> Told<DynamicImage> {
    let mut all = RgbImage::new(3 * MOMENT, 2 * MOMENT);
    // A loop ends where it begins, so its last moment would be the first one again.
    let steps = if movement.loops { 6.0 } else { 5.0 };
    for index in 0..6 {
        let drawing = draw(movement.seconds * index as f32 / steps)?.into_rgb8();
        let (x, y) = (index % 3 * MOMENT, index / 3 * MOMENT);
        imageops::replace(&mut all, &drawing, x.into(), y.into());
    }
    Ok(all.into())
}

fn draw(model: &Model, camera: Camera, view: View, size: u32) -> Told<DynamicImage> {
    let view = View { grid: false, ..view };
    let drawing = lp_viewport::picture(model, camera, view, (size, size));
    let drawing = drawing.ok_or(NO_DRIVER)?;
    Ok(on(&drawing, |_, _| PLAIN).into())
}

fn open(file: &Path) -> Told<DynamicImage> {
    let read = || {
        let mut reader = ImageReader::open(file)?.with_guessed_format()?;
        reader.limits(effects::import::limits());
        reader.decode()
    };
    read().map_err(|_| MISSING.into())
}

fn shown(label: &str, image: DynamicImage, longest: u32) -> Told<Shown> {
    let jpeg = jpeg(&solid(&reduced(image, longest)))?;
    Ok(Shown { label: label.into(), jpeg })
}

fn jpeg(image: &RgbImage) -> Told<Vec<u8>> {
    let mut jpeg = Cursor::new(Vec::new());
    let encoder = JpegEncoder::new_with_quality(&mut jpeg, QUALITY);
    image.write_with_encoder(encoder).map_err(|_| "The picture could not be sent.")?;
    Ok(jpeg.into_inner())
}

fn reduced(image: DynamicImage, longest: u32) -> DynamicImage {
    if image.width().max(image.height()) <= longest {
        return image;
    }
    image.resize(longest, longest, FilterType::Triangle)
}

/// Puts light checks behind what is transparent.
fn solid(image: &DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    on(&image.to_rgba8(), |x, y| if (x / 16 + y / 16) % 2 == 0 { 214 } else { 196 })
}

/// Puts these greys behind a picture.
fn on(image: &RgbaImage, grey: impl Fn(u32, u32) -> u32) -> RgbImage {
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, alpha] = image.get_pixel(x, y).0;
        let (alpha, behind) = (u32::from(alpha), grey(x, y));
        Rgb([r, g, b].map(|c| ((u32::from(c) * alpha + behind * (255 - alpha)) / 255) as u8))
    })
}

/// One picture of what a work has made. Nothing is said if it cannot be drawn, because the files
/// are fine.
pub async fn preview(shop: &Arc<Shop>, results: &[Entry]) -> Vec<Shown> {
    let Some(last) = results.last() else { return Vec::new() };
    let pictures: Vec<&Entry> = results.iter().filter(|entry| entry.is == last.is).collect();
    if matches!(last.is, "picture" | "cut_out" | "texture") {
        let files = pictures.iter().map(|entry| (entry.id, entry.file.clone())).collect();
        return slowly(move || sheet(files)).await.ok().flatten().into_iter().collect();
    }
    let Ok(job) = shop.result(last.id).await else { return Vec::new() };
    let (paths, label) = (shop.paths.clone(), format!("Result {}", last.id));
    let drawn = slowly(move || {
        let image = drawing(&job, &paths)?;
        shown(&label, image, SMALL_DRAWING).ok()
    });
    drawn.await.ok().flatten().into_iter().collect()
}

/// The drawing that the app shows in its lists, too.
fn drawing(job: &Job, paths: &ProjectPaths) -> Option<DynamicImage> {
    let file = cover_file(job, paths)?;
    let library = paths.library();
    let image = match Surface::of(job, &library) {
        Some(surface) => effects::surface::ball(&surface, &file),
        None => effects::model::cover(&library.join(file_of(job)?), &file),
    };
    Some(on(&image.ok()?.into_rgba8(), |_, _| PLAIN).into())
}

/// All pictures in one, in rows from left to right.
fn sheet(files: Vec<(i64, PathBuf)>) -> Option<Shown> {
    const GAP: u32 = 8;
    let columns = (files.len() as f64).sqrt().ceil() as u32;
    let side = (PREVIEW - GAP * (columns - 1)) / columns;
    let mut images = Vec::new();
    let mut names = Vec::new();
    for (id, file) in files {
        images.push(solid(&reduced(open(&file).ok()?, side)));
        names.push(id.to_string());
    }
    if let [image] = images.as_slice() {
        return Some(Shown { label: format!("Result {}", names[0]), jpeg: jpeg(image).ok()? });
    }
    let width = images.iter().map(RgbImage::width).max()?;
    let height = images.iter().map(RgbImage::height).max()?;
    let rows = (images.len() as u32).div_ceil(columns);
    let all = (columns * (width + GAP) - GAP, rows * (height + GAP) - GAP);
    let mut sheet = RgbImage::from_pixel(all.0, all.1, Rgb([255; 3]));
    for (index, image) in images.iter().enumerate() {
        let (column, row) = (index as u32 % columns, index as u32 / columns);
        let (x, y) = (column * (width + GAP), row * (height + GAP));
        imageops::replace(&mut sheet, image, x.into(), y.into());
    }
    let label = format!("From left to right, row by row: results {}", names.join(", "));
    Some(Shown { label, jpeg: jpeg(&sheet).ok()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_pictures_share_one_sheet() {
        let folder = tempfile::tempdir().unwrap();
        let files = (1..=3).map(|id| {
            let file = folder.path().join(format!("{id}.png"));
            let color = Rgb([40 * id as u8, 0, 0]);
            RgbImage::from_pixel(1024, 512, color).save(&file).unwrap();
            (id, file)
        });
        let shown = sheet(files.collect()).unwrap();
        assert!(shown.label.ends_with("results 1, 2, 3"), "{}", shown.label);
        let sheet = image::load_from_memory(&shown.jpeg).unwrap().into_rgb8();
        assert_eq!(sheet.dimensions(), (768, 388));
        let red = |x, y| sheet.get_pixel(x, y).0[0];
        assert!(red(100, 100) < 60 && red(500, 100) < 100 && red(100, 300) < 140);
        assert!(red(500, 300) > 240, "nothing is there");
    }

    #[test]
    fn nothing_is_shown_as_checks() {
        let clear = DynamicImage::from(RgbaImage::new(32, 32));
        let image = solid(&clear);
        assert_ne!(image.get_pixel(0, 0), image.get_pixel(16, 0));
    }
}
