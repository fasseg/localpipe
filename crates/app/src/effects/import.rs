//! Turns any picture into a PNG in the library's folder for inputs.

use std::fs::File;
use std::io::{BufReader, Cursor, Write};
use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage};
use lp_core::ProjectPaths;
use sha2::{Digest, Sha256};

use crate::state::create::{Measured, Source};
use crate::state::training::Found;

/// More detail than any model uses.
const MAX_SIDE: u32 = 4096;
/// Protects against small files that unpack to something huge.
const MAX_MEMORY: u64 = 1 << 30;
/// No description is longer. A larger text file belongs to something else.
const MAX_TEXT: u64 = 16 << 10;

pub fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(30_000);
    limits.max_image_height = Some(30_000);
    limits.max_alloc = Some(MAX_MEMORY);
    limits
}

/// Copies the picture at `file` into the library. Errors are sentences for the user.
pub fn picture(file: &Path, paths: &ProjectPaths) -> Result<Source, String> {
    let image = reduce(open(file)?);
    save(&without_transparency(image).into(), paths)
}

/// Like [`picture`], but a transparent background stays. Also returns what the object is called.
pub fn object(file: &Path, paths: &ProjectPaths) -> Result<(String, Source), String> {
    let image = reduce(open(file)?);
    let image = if image.color().has_alpha() {
        image.into_rgba8().into()
    } else {
        image.into_rgb8().into()
    };
    let name = file.file_stem().unwrap_or_default().to_string_lossy().replace(['_', '-'], " ");
    Ok((crate::format::plain(name.trim(), 60), save(&image, paths)?))
}

/// Copies pictures to learn from, all at the same time. A text file with the same name next to a
/// picture says what it shows.
pub fn for_training(files: &[PathBuf], paths: &ProjectPaths) -> Vec<Result<Found, String>> {
    std::thread::scope(|scope| {
        let threads: Vec<_> =
            files.iter().map(|file| scope.spawn(move || one_for_training(file, paths))).collect();
        let failed = |_| Err("A picture could not be read.".to_owned());
        threads.into_iter().map(|thread| thread.join().unwrap_or_else(failed)).collect()
    })
}

fn one_for_training(file: &Path, paths: &ProjectPaths) -> Result<Found, String> {
    if file.is_dir() {
        let name =
            crate::format::plain(&file.file_name().unwrap_or_default().to_string_lossy(), 60);
        return Err(format!("{name} is a folder. Choose the pictures that are in it."));
    }
    let image = without_transparency(reduce(open(file)?));
    let size = image.dimensions();
    let source = save(&image.into(), paths)?;
    Ok(Found { file: source.path, size, text: text_beside(file) })
}

fn text_beside(picture: &Path) -> Option<String> {
    let file = picture.with_extension("txt");
    let is_short = std::fs::metadata(&file).is_ok_and(|about| about.len() <= MAX_TEXT);
    let text = is_short.then(|| std::fs::read_to_string(file).ok()).flatten()?;
    let text = text.trim_start_matches('\u{feff}').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn save(image: &DynamicImage, paths: &ProjectPaths) -> Result<Source, String> {
    let path = store(image, paths).map_err(|e| not_saved(&e))?;
    let size = Measured::Known(image.width(), image.height());
    Ok(Source { path: path.to_string_lossy().into_owned(), size })
}

fn open(file: &Path) -> Result<DynamicImage, String> {
    let name = file.file_name().unwrap_or(file.as_os_str()).to_string_lossy();
    let name = crate::format::plain(&name, 60);
    let opened = File::open(file).map_err(|error| {
        tracing::warn!("cannot open {}: {error}", file.display());
        format!("{name} could not be opened. Check that the file exists and that you may read it.")
    })?;
    decode(opened).map_err(|error| {
        tracing::warn!("cannot decode {}: {error}", file.display());
        format!("{name} is not a picture that localpipe can read. Use a PNG, JPEG or WebP file.")
    })
}

pub fn mask(mask: GrayImage, paths: &ProjectPaths) -> Result<PathBuf, String> {
    store(&mask.into(), paths).map_err(|e| not_saved(&e))
}

fn not_saved(error: &dyn std::fmt::Display) -> String {
    tracing::error!("cannot save an input: {error}");
    "The picture could not be saved in the library. Check that the disk is not full.".into()
}

/// Upright, as the camera was held.
fn decode(file: File) -> image::ImageResult<DynamicImage> {
    let mut reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    reader.limits(limits());
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn reduce(image: DynamicImage) -> DynamicImage {
    if image.width().max(image.height()) > MAX_SIDE {
        image.resize(MAX_SIDE, MAX_SIDE, FilterType::Lanczos3)
    } else {
        image
    }
}

fn without_transparency(image: DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let image = image.into_rgba8();
    RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, alpha] = image.get_pixel(x, y).0;
        let on_white = |c: u8| {
            let alpha = u32::from(alpha);
            ((u32::from(c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
        };
        image::Rgb([r, g, b].map(on_white))
    })
}

/// The file is named after its content, so the same picture is only stored once.
fn store(image: &DynamicImage, paths: &ProjectPaths) -> anyhow::Result<PathBuf> {
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png)?;
    let png = png.into_inner();
    let hash: String = Sha256::digest(&png).iter().map(|byte| format!("{byte:02x}")).collect();
    let folder = paths.inputs();
    let target = folder.join(format!("{hash}.png"));
    if !target.is_file() {
        std::fs::create_dir_all(&folder)?;
        let mut file = tempfile::NamedTempFile::new_in(&folder)?;
        file.write_all(&png)?;
        file.persist(&target)?;
    }
    Ok(target.strip_prefix(paths.library())?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn project() -> (tempfile::TempDir, ProjectPaths) {
        let folder = tempfile::tempdir().unwrap();
        let paths = ProjectPaths::new(folder.path());
        (folder, paths)
    }

    fn stored(source: &Source, paths: &ProjectPaths) -> RgbImage {
        image::open(paths.library().join(&source.path)).unwrap().into_rgb8()
    }

    /// A JPEG whose EXIF data says that it has to be turned.
    fn jpeg_with_orientation(image: &RgbImage, orientation: u8) -> Vec<u8> {
        let mut jpeg = Cursor::new(Vec::new());
        image.write_to(&mut jpeg, ImageFormat::Jpeg).unwrap();
        let jpeg = jpeg.into_inner();
        let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        exif.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
        let length = (exif.len() as u16 + 2).to_be_bytes();
        [&jpeg[..2], &[0xff, 0xe1], &length, &exif, &jpeg[2..]].concat()
    }

    #[test]
    fn photos_are_turned_upright() {
        let (folder, paths) = project();
        // The left half is red. Turned by 90 degrees clockwise, the top half is.
        let image = RgbImage::from_fn(64, 32, |x, _| {
            if x < 32 { image::Rgb([220, 30, 30]) } else { image::Rgb([30, 30, 220]) }
        });
        let file = folder.path().join("photo.jpg");
        std::fs::write(&file, jpeg_with_orientation(&image, 6)).unwrap();
        let source = picture(&file, &paths).unwrap();
        assert_eq!(source.size, Measured::Known(32, 64));
        let upright = stored(&source, &paths);
        assert!(upright.get_pixel(16, 8).0[0] > 180 && upright.get_pixel(16, 56).0[2] > 180);
    }

    #[test]
    fn transparency_becomes_white() {
        let (folder, paths) = project();
        let mut image = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 0, 0]));
        image.put_pixel(1, 1, Rgba([10, 20, 30, 255]));
        image.put_pixel(2, 2, Rgba([0, 0, 0, 128]));
        let file = folder.path().join("sprite.png");
        image.save(&file).unwrap();
        let stored = stored(&picture(&file, &paths).unwrap(), &paths);
        assert_eq!(stored.get_pixel(0, 0).0, [255, 255, 255]);
        assert_eq!(stored.get_pixel(1, 1).0, [10, 20, 30]);
        assert_eq!(stored.get_pixel(2, 2).0, [127, 127, 127]);
    }

    #[test]
    fn objects_keep_their_transparency_and_get_a_name() {
        let (folder, paths) = project();
        let file = folder.path().join("old_iron-lantern.png");
        RgbaImage::from_pixel(8, 8, Rgba([10, 20, 30, 0])).save(&file).unwrap();
        let (name, source) = object(&file, &paths).unwrap();
        assert_eq!(name, "old iron lantern");
        let stored = image::open(paths.library().join(&source.path)).unwrap();
        assert_eq!(stored.into_rgba8().get_pixel(4, 4).0[3], 0);
    }

    #[test]
    fn large_pictures_are_reduced_and_equal_ones_share_a_file() {
        let (folder, paths) = project();
        let file = folder.path().join("wide.png");
        RgbImage::new(5000, 100).save(&file).unwrap();
        let first = picture(&file, &paths).unwrap();
        assert_eq!(first.size, Measured::Known(4096, 82));
        let copy = folder.path().join("copy.png");
        std::fs::copy(&file, &copy).unwrap();
        assert_eq!(picture(&copy, &paths).unwrap(), first);
        assert_eq!(std::fs::read_dir(paths.inputs()).unwrap().count(), 1);

        let name = Path::new(&first.path);
        assert!(name.starts_with("inputs"));
        let bytes = std::fs::read(paths.library().join(name)).unwrap();
        let hash: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(name.file_stem().unwrap().to_str(), Some(hash.as_str()));
    }

    #[test]
    fn problems_are_explained() {
        let (folder, paths) = project();
        let missing = picture(&folder.path().join("no.png"), &paths).unwrap_err();
        assert!(missing.contains("no.png could not be opened"), "{missing}");
        let file = folder.path().join("notes.txt");
        std::fs::write(&file, "hello").unwrap();
        assert!(picture(&file, &paths).unwrap_err().contains("not a picture"));
        assert!(!paths.inputs().exists());
    }
}
