//! Renders a character in every test pose into one picture, to judge a skeleton and the poses:
//!
//! `cargo run -p lp-viewport --example poses -- character.glb poses.png`
//!
//! The rows show the poses in the order of `Pose::ALL`, two in a row, each from the front and from
//! its left side. With ids from `movements/movements.toml` or the word `movements` for all of them,
//! every row shows eight moments of one movement instead. `clay` leaves out the colours.

use std::path::Path;
use std::process::ExitCode;

use image::{Rgba, RgbaImage, imageops};
use lp_core::Movement;
use lp_core::movement::Act;
use lp_core::rig::Pose;
use lp_viewport::{Camera, Model, Shading, Side, View, picture};

const CELL: (u32, u32) = (440, 440);
/// Of one moment of a movement.
const SMALL: (u32, u32) = (260, 260);
const MOMENTS: u32 = 8;
const BACKGROUND: Rgba<u8> = Rgba([0x13, 0x13, 0x13, 0xff]);

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [model, output, options @ ..] = arguments.as_slice() else {
        eprintln!("usage: poses <character.glb> <picture.png> [clay] [movements | id ...]");
        return ExitCode::FAILURE;
    };
    match sheet(Path::new(model), options)
        .and_then(|sheet| sheet.save(output).map_err(|problem| problem.to_string()))
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

/// One small picture of the sheet.
struct Cell {
    side: Side,
    act: Act,
    time: f32,
}

fn sheet(path: &Path, options: &[String]) -> Result<RgbaImage, String> {
    let model = Model::load(path).map_err(|problem| problem.to_string())?;
    if !model.has_skeleton() {
        return Err("this model has no skeleton".into());
    }
    let mut shading = Shading::Lit;
    let mut movements: Vec<&'static Movement> = Vec::new();
    for option in options {
        match option.as_str() {
            "clay" => shading = Shading::Clay,
            "movements" => movements.extend(Movement::all()),
            id => movements.push(Movement::find(id).ok_or(format!("no movement is called {id}"))?),
        }
    }
    let (columns, size, cells) = if movements.is_empty() {
        let sides = |pose: Pose| {
            [Side::Front, Side::Left].map(|side| Cell { side, act: pose.into(), time: 0.0 })
        };
        (4, CELL, Pose::ALL.into_iter().flat_map(sides).collect())
    } else {
        let moments = |movement: &'static Movement| {
            // The last moment of a loop is its first one.
            let steps = if movement.loops { MOMENTS } else { MOMENTS - 1 };
            (0..MOMENTS).map(move |moment| {
                let time = movement.seconds * moment as f32 / steps as f32;
                Cell { side: Side::Corner, act: movement.into(), time }
            })
        };
        (MOMENTS, SMALL, movements.into_iter().flat_map(moments).collect::<Vec<_>>())
    };
    let rows = (cells.len() as u32).div_ceil(columns);
    let mut sheet = RgbaImage::from_pixel(size.0 * columns, size.1 * rows, BACKGROUND);
    for (index, Cell { side, act, time }) in (0..).zip(cells) {
        // From a little further away, so that raised arms stay in the picture.
        let camera = Camera::default().looking_from(side).fitted_for_poses();
        let view = View { shading, act, time, ..View::default() };
        let taken = picture(&model, camera, view, size).ok_or("there is no graphics driver")?;
        let (x, y) = (index % columns * size.0, index / columns * size.1);
        imageops::overlay(&mut sheet, &taken, x.into(), y.into());
    }
    Ok(sheet)
}
