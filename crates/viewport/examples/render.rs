//! Renders a GLB to a PNG without a window, to judge the viewer by its pictures:
//!
//! `cargo run -p lp-viewport --example render -- chest.glb chest.png side=front shading=clay`
//!
//! Options, all as `name=value`: `side` (corner, front, back, left, right, top, bottom), `turn`
//! (`x,y`, as if dragged by that many pixels), `zoom` (steps of the wheel), `shading` (lit, clay,
//! colour, normals, roughness, metallic, uv), `wireframe`, `collision` and `grid` (`yes` or `no`),
//! `level`, `light` (degrees), `pose` (rest, arms_down, arms_up, guard, squat, kick, twist) or
//! `movement` (an id of `movements/movements.toml`) for a model with a skeleton, `time` (seconds
//! into the movement), `size` (`800x600`), `over` (a
//! colour such as `131313` to put behind the picture; without it the background stays
//! transparent) and `measure` (`yes` also prints how long a second copy of the model takes to
//! reach the graphics card, and a picture on average).
//!
//! Instead of a GLB, a folder with the pictures of a material: `base_color.png`, `normal.png`,
//! and `orm.png` or `roughness.png` with `occlusion.png`. For it there are also `body` (ball,
//! block, ground), `repeat` (metres), `relief`, `gloss` and `metal` (none, all, grey_parts); with
//! one of the last three, all of them replace what is stored.

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use iced::Vector;
use lp_core::Movement;
use lp_core::material::{Look, Metal};
use lp_core::rig::Pose;
use lp_viewport::{
    Body, Camera, LoadError, MaterialFiles, Model, Shading, Side, SurfaceFiles, View, picture,
};

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [model, output, options @ ..] = arguments.as_slice() else {
        eprintln!("usage: render <model.glb or folder> <picture.png> [name=value ...]");
        return ExitCode::FAILURE;
    };
    match render(Path::new(model), Path::new(output), options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

fn load(path: &Path, repeat: f32) -> Result<Model, LoadError> {
    if !path.is_dir() {
        return Model::load(path);
    }
    let packed = path.join("orm.png");
    let surface = if packed.exists() {
        SurfaceFiles::Packed(packed)
    } else {
        let (roughness, occlusion) = (path.join("roughness.png"), path.join("occlusion.png"));
        SurfaceFiles::Separate { roughness, occlusion }
    };
    let (base_color, normal) = (path.join("base_color.png"), path.join("normal.png"));
    Model::material(&MaterialFiles { base_color, normal, surface }, repeat)
}

fn render(model: &Path, output: &Path, options: &[String]) -> Result<(), String> {
    let mut camera = Camera::default();
    let mut view = View::default();
    let mut size = (1024, 768);
    let mut over = None;
    let mut measure = false;
    let mut repeat = 1.0;
    for option in options {
        let (name, value) =
            option.split_once('=').ok_or(format!("{option}: expected name=value"))?;
        let wrong = || format!("{option}: this value is not understood");
        let number = || value.parse::<f32>().map_err(|_| wrong());
        let switch = || match value {
            "yes" => Ok(true),
            "no" => Ok(false),
            _ => Err(wrong()),
        };
        match name {
            "side" => {
                camera = camera.looking_from(match value {
                    "corner" => Side::Corner,
                    "front" => Side::Front,
                    "back" => Side::Back,
                    "left" => Side::Left,
                    "right" => Side::Right,
                    "top" => Side::Top,
                    "bottom" => Side::Bottom,
                    _ => return Err(wrong()),
                });
            }
            "turn" => {
                let (x, y) = value.split_once(',').ok_or_else(wrong)?;
                let by =
                    Vector::new(x.parse().map_err(|_| wrong())?, y.parse().map_err(|_| wrong())?);
                camera = camera.turned(by);
            }
            "zoom" => camera = camera.zoomed(number()?),
            "shading" => {
                view.shading = match value {
                    "lit" => Shading::Lit,
                    "clay" => Shading::Clay,
                    "colour" => Shading::Colour,
                    "normals" => Shading::Normals,
                    "roughness" => Shading::Roughness,
                    "metallic" => Shading::Metallic,
                    "uv" => Shading::Uv,
                    _ => return Err(wrong()),
                };
            }
            "wireframe" => view.wireframe = switch()?,
            "collision" => view.collision = switch()?,
            "grid" => view.grid = switch()?,
            "level" => view.level = value.parse().map_err(|_| wrong())?,
            "light" => view.light = number()?,
            "pose" => {
                let named =
                    |pose: &Pose| format!("{pose:?}").to_lowercase() == value.replace('_', "");
                view.act = Pose::ALL.into_iter().find(named).ok_or_else(wrong)?.into();
            }
            "movement" => view.act = Movement::find(value).ok_or_else(wrong)?.into(),
            "time" => view.time = number()?,
            "body" => {
                let named = |body: &&Body| format!("{body:?}").to_lowercase() == value;
                view.level = Body::ALL.iter().find(named).ok_or_else(wrong)?.level();
            }
            "repeat" => repeat = number()?,
            "relief" => view.look.get_or_insert_default().relief = number()?,
            "gloss" => view.look.get_or_insert_default().gloss = number()?,
            "metal" => {
                let metal = Metal::ALL.into_iter().find(|metal| metal.id() == value);
                let look: &mut Look = view.look.get_or_insert_default();
                look.metal = metal.ok_or_else(wrong)?;
            }
            "size" => {
                let (width, height) = value.split_once('x').ok_or_else(wrong)?;
                size = (width.parse().map_err(|_| wrong())?, height.parse().map_err(|_| wrong())?);
            }
            "measure" => measure = switch()?,
            "over" => {
                let colour = u32::from_str_radix(value, 16).map_err(|_| wrong())?;
                over = Some([16, 8, 0].map(|shift| (colour >> shift) as u8));
            }
            _ => return Err(format!("{option}: there is no such option")),
        }
    }

    let path = model;
    let started = Instant::now();
    let model = load(path, repeat).map_err(|problem| problem.to_string())?;
    let loaded = started.elapsed();
    let mut pixels =
        picture(&model, camera, view, size).ok_or("there is no usable graphics driver")?;
    let first = started.elapsed() - loaded;
    println!(
        "{} triangles in {} levels, {} collision shapes, textures up to {:?}, {}",
        model.levels()[0].triangles,
        model.levels().len(),
        model.collision_shapes(),
        model.texture_size(),
        if model.has_skeleton() { "with a skeleton" } else { "no skeleton" },
    );
    println!("loaded in {loaded:.0?}, graphics driver started and first picture after {first:.0?}");
    if measure {
        // A second copy has to be sent to the graphics card again, which is running by now.
        let copy = load(path, repeat).map_err(|problem| problem.to_string())?;
        let sent = Instant::now();
        picture(&copy, camera, view, size).ok_or("the picture of the copy failed")?;
        let sent = sent.elapsed();
        const PICTURES: u32 = 20;
        let further = Instant::now();
        for _ in 0..PICTURES {
            picture(&copy, camera, view, size).ok_or("a further picture failed")?;
        }
        let each = further.elapsed() / PICTURES;
        println!(
            "a copy was sent to the graphics card and drawn in {sent:.0?}, then {each:.1?} a picture"
        );
    }

    if let Some(colour) = over {
        // Mixed the way a window does it.
        for pixel in pixels.pixels_mut() {
            let covered = f32::from(pixel[3]) / 255.0;
            for channel in 0..3 {
                let mixed = f32::from(pixel[channel]) * covered
                    + f32::from(colour[channel]) * (1.0 - covered);
                pixel[channel] = mixed.round() as u8;
            }
            pixel[3] = 255;
        }
    }
    pixels.save(output).map_err(|problem| problem.to_string())
}
