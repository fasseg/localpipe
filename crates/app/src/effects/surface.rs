//! Slow work for materials: loading them for the viewer, and their pictures.

use std::io;
use std::path::Path;

use image::{DynamicImage, ImageReader, ImageResult, RgbaImage, imageops};
use lp_viewport::{Camera, LoadError, Model};

use super::{import, model};
use crate::state::materials::Solid;
use crate::state::materials::item::Surface;

/// Copies of a texture next to each other.
const COPIES: u32 = 3;
/// Larger pictures are drawn in parts, between which fine lines appear.
const LARGEST: u32 = 2048;

pub fn load(solid: &Solid) -> Result<Model, String> {
    let (surface, size) = match solid {
        Solid::Pieces(file) => return model::load(file),
        Solid::Surface(surface, size) => (surface, *size),
    };
    Model::material(&surface.files(), size).map_err(|error| {
        tracing::warn!("cannot load {}: {error}", surface.base_color.display());
        match error {
            LoadError::Read(error) if error.kind() == io::ErrorKind::NotFound => {
                "A picture of this material is missing. It may have been moved or deleted.".into()
            }
            LoadError::Read(_) => {
                "The pictures of this material cannot be read. Check that you may read them.".into()
            }
            LoadError::Invalid(_) => {
                "The pictures of this material are damaged. Make it again.".into()
            }
        }
    })
}

/// The picture of a material for lists. It is drawn once and then kept in `file`.
pub fn ball(surface: &Surface, file: &Path) -> ImageResult<DynamicImage> {
    /// About as large as the ball, so that the pattern is seen well.
    const SIZE: f32 = 1.0;
    if let Ok(saved) = image::open(file) {
        return Ok(saved);
    }
    model::render(Model::material(&surface.files(), SIZE), Camera::default(), file)
}

/// A texture several times next to each other in one picture. Separate pictures would get fine
/// lines between them, which look as if the edges did not fit.
pub fn repeated(file: &Path, sideways: bool) -> ImageResult<DynamicImage> {
    let mut reader = ImageReader::open(file)?.with_guessed_format()?;
    reader.limits(import::limits());
    let image = reader.decode()?.into_rgba8();
    let side = LARGEST / COPIES;
    let scale = (f64::from(side) / f64::from(image.width().max(image.height()))).min(1.0);
    let small = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
    // Every new pixel is the mean of the ones below it, never of any beyond the edge.
    let image = imageops::thumbnail(&image, small(image.width()), small(image.height()));
    let (width, height) = image.dimensions();
    let down = if sideways { 1 } else { COPIES };
    let row = width as usize * 4;
    let line = |y: u32| {
        let start = (y % height) as usize * row;
        image.as_raw()[start..start + row].repeat(COPIES as usize)
    };
    let pixels = (0..height * down).flat_map(line).collect();
    let all = RgbaImage::from_raw(width * COPIES, height * down, pixels);
    Ok(all.expect("the buffer has the right length").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn a_repeated_texture_has_no_lines_between_its_copies() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("texture.png");
        // One wave in each direction, so that opposite edges fit.
        let side = 1024;
        let wave = |at: u32| (at as f32 / side as f32 * std::f32::consts::TAU).sin() * 60.0;
        let image = RgbaImage::from_fn(side, side, |x, y| {
            let grey = (128.0 + wave(x) + wave(y)) as u8;
            Rgba([grey, grey, grey, 255])
        });
        image.save(&file).unwrap();

        let all = repeated(&file, false).unwrap().into_rgba8();
        assert_eq!(all.dimensions(), (2046, 2046));
        let step = |x: u32| all.get_pixel(x, 300).0[0].abs_diff(all.get_pixel(x + 1, 300).0[0]);
        assert!((0..2045).map(step).max().unwrap() <= 1, "no jump, also not between two copies");
        assert_eq!(all.get_pixel(10, 20), all.get_pixel(10 + 682, 20 + 1364));
        assert_eq!(repeated(&file, true).unwrap().into_rgba8().dimensions(), (2046, 682));
    }
}
