//! Slow work for 3D models: loading them, their pictures, and judging what they are made from.

use std::io;
use std::path::Path;

use image::{DynamicImage, ImageError, ImageReader, ImageResult, RgbaImage};
use lp_viewport::{Camera, LoadError, Model, Shading, Side, View};

use super::import;
use crate::state::studio::Seen;

const COVER_SIDE: u32 = 512;
/// Of 255. Fainter pixels count as background.
const VISIBLE: u8 = 16;
/// Clearly part of the object, and not its soft shadow.
const SOLID: u8 = 128;
/// Share of the picture that has to be see-through before its background counts as removed.
const REAL_BACKGROUND: f32 = 0.03;
const NOTHING: f32 = 0.001;
/// Share of an edge that the object has to cover. Less is a stray pixel or a tip.
const TOUCHING: f32 = 0.01;

pub fn load(path: &Path) -> Result<Model, String> {
    Model::load(path).map_err(|error| {
        tracing::warn!("cannot load {}: {error}", path.display());
        match error {
            LoadError::Read(error) if error.kind() == io::ErrorKind::NotFound => {
                "The file of this 3D model is missing. It may have been moved or deleted.".into()
            }
            LoadError::Read(_) => {
                "The file of this 3D model cannot be read. Check that you may read it.".into()
            }
            LoadError::Invalid(_) => "The file of this 3D model is damaged. Make it again.".into(),
        }
    })
}

/// The picture of a 3D model for lists. It is rendered once and then kept in `file`.
pub fn cover(model: &Path, file: &Path) -> ImageResult<DynamicImage> {
    if let Ok(saved) = image::open(file) {
        return Ok(saved);
    }
    render(Model::load(model), Camera::default().looking_from(Side::Corner), file)
}

/// Draws a model that was just loaded and keeps the picture in `file`.
pub fn render(
    model: Result<Model, LoadError>,
    camera: Camera,
    file: &Path,
) -> ImageResult<DynamicImage> {
    let failed = |text: String| ImageError::IoError(io::Error::other(text));
    let model = model.map_err(|error| failed(error.to_string()))?;
    let view = View { shading: Shading::Lit, grid: false, ..View::default() };
    let picture = lp_viewport::picture(&model, camera, view, (COVER_SIDE, COVER_SIDE))
        .ok_or_else(|| failed("no graphics driver can render it".into()))?;
    if let Err(error) = save(&picture, file) {
        // It is only made again next time.
        tracing::warn!("cannot save {}: {error}", file.display());
    }
    Ok(picture.into())
}

/// Appears under its name only when it is complete.
fn save(picture: &RgbaImage, file: &Path) -> anyhow::Result<()> {
    let folder = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let mut unfinished = tempfile::NamedTempFile::new_in(folder)?;
    picture.write_to(&mut io::BufWriter::new(&mut unfinished), image::ImageFormat::Png)?;
    unfinished.persist(file)?;
    Ok(())
}

pub fn delete_cover(file: &Path) {
    if let Err(error) = std::fs::remove_file(file)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!("cannot delete {}: {error}", file.display());
    }
}

/// `None` if the picture cannot be read.
pub fn inspect(file: &Path) -> Option<Seen> {
    let mut reader = ImageReader::open(file).ok()?.with_guessed_format().ok()?;
    reader.limits(import::limits());
    let image = reader.decode().ok()?;
    let size = (image.width(), image.height());
    if !image.color().has_alpha() {
        return Some(Seen { size, transparent: false, cut_off: false, empty: false });
    }
    Some(judge(&image.into_rgba8()))
}

fn judge(image: &RgbaImage) -> Seen {
    let (width, height) = image.dimensions();
    let share = |count: usize, of: u32| count as f32 / of.max(1) as f32;
    let visible = image.pixels().filter(|pixel| pixel.0[3] >= VISIBLE).count();
    let covered = share(visible, width * height);

    let is_solid = |x: u32, y: u32| image.get_pixel(x, y).0[3] >= SOLID;
    let row = |y: u32| share((0..width).filter(|x| is_solid(*x, y)).count(), width);
    let column = |x: u32| share((0..height).filter(|y| is_solid(x, *y)).count(), height);
    let edges = [row(0), row(height - 1), column(0), column(width - 1)];
    Seen {
        size: (width, height),
        transparent: covered < 1.0 - REAL_BACKGROUND,
        cut_off: edges.into_iter().any(|share| share > TOUCHING),
        empty: covered < NOTHING,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// A solid box on a transparent background.
    fn object(x: std::ops::Range<u32>, y: std::ops::Range<u32>) -> Seen {
        judge(&RgbaImage::from_fn(200, 100, |px, py| {
            Rgba([90, 90, 90, if x.contains(&px) && y.contains(&py) { 255 } else { 0 }])
        }))
    }

    #[test]
    fn an_object_at_the_edge_is_noticed() {
        let free = object(20..180, 20..80);
        assert!(free.transparent && !free.cut_off && !free.empty);
        assert!(object(20..180, 20..100).cut_off, "at the bottom");
        assert!(object(0..50, 20..80).cut_off, "at the left");
        assert!(!object(20..22, 20..100).cut_off, "a thin tip");
        assert!(object(0..0, 0..0).empty);
    }

    #[test]
    fn a_picture_without_background_is_told_from_an_ordinary_one() {
        assert!(!object(0..200, 0..100).transparent);
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("photo.png");
        image::RgbImage::new(640, 480).save(&file).unwrap();
        let seen = inspect(&file).unwrap();
        assert_eq!((seen.size, seen.transparent, seen.cut_off), ((640, 480), false, false));
        assert_eq!(inspect(&folder.path().join("missing.png")), None);
    }

    #[test]
    fn unusable_models_are_explained() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("model.glb");
        assert!(load(&file).unwrap_err().contains("missing"));
        std::fs::write(&file, "nonsense").unwrap();
        assert!(load(&file).unwrap_err().contains("damaged"));
        assert!(cover(&file, &folder.path().join("covers/1.png")).is_err());
        assert!(!folder.path().join("covers").exists());
    }

    #[test]
    fn a_saved_cover_is_used_until_it_is_deleted() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("covers/7-model.png");
        save(&RgbaImage::new(8, 8), &file).unwrap();
        let model = folder.path().join("missing.glb");
        assert_eq!(cover(&model, &file).unwrap().width(), 8);
        delete_cover(&file);
        assert!(!file.exists() && cover(&model, &file).is_err());
        delete_cover(&file);
    }
}
