//! Renders a character in every test pose into one picture, to judge a skeleton and the poses:
//!
//! `cargo run -p lp-viewport --example poses -- character.glb poses.png`
//!
//! The first four rows show the poses in the order of `Pose::ALL`, two in a row, each from the
//! front and from its left side. The last two rows show eight moments of the walk.

use std::path::Path;
use std::process::ExitCode;

use image::{Rgba, RgbaImage, imageops};
use lp_core::rig::Pose;
use lp_viewport::{Camera, Model, Shading, Side, View, picture};

const CELL: (u32, u32) = (440, 440);
const BACKGROUND: Rgba<u8> = Rgba([0x13, 0x13, 0x13, 0xff]);

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [model, output, options @ ..] = arguments.as_slice() else {
        eprintln!("usage: poses <character.glb> <picture.png> [clay]");
        return ExitCode::FAILURE;
    };
    let shading =
        if options.iter().any(|option| option == "clay") { Shading::Clay } else { Shading::Lit };
    match sheet(Path::new(model), shading)
        .and_then(|sheet| sheet.save(output).map_err(|problem| problem.to_string()))
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("{problem}");
            ExitCode::FAILURE
        }
    }
}

fn sheet(path: &Path, shading: Shading) -> Result<RgbaImage, String> {
    let model = Model::load(path).map_err(|problem| problem.to_string())?;
    if !model.has_skeleton() {
        return Err("this model has no skeleton".into());
    }
    let mut sheet = RgbaImage::from_pixel(CELL.0 * 4, CELL.1 * 6, BACKGROUND);
    let mut cell = |column: u32, row: u32, side: Side, pose: Pose, time: f32| {
        // From a little further away, so that raised arms stay in the picture.
        let camera = Camera::default().looking_from(side).zoomed(-1.7);
        let view = View { shading, pose, time, ..View::default() };
        let taken = picture(&model, camera, view, CELL).ok_or("there is no graphics driver")?;
        imageops::overlay(&mut sheet, &taken, i64::from(column * CELL.0), i64::from(row * CELL.1));
        Ok::<(), String>(())
    };
    for (index, pose) in Pose::ALL.into_iter().enumerate() {
        let (column, row) = (index as u32 % 2 * 2, index as u32 / 2);
        cell(column, row, Side::Front, pose, 0.275)?;
        cell(column + 1, row, Side::Left, pose, 0.275)?;
    }
    for moment in 0..8 {
        cell(moment % 4, 4 + moment / 4, Side::Corner, Pose::Walk, moment as f32 * 1.1 / 8.0)?;
    }
    Ok(sheet)
}
