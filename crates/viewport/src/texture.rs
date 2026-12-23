//! Finds the pictures that the materials of a model use and decodes them, each one once.

use std::io::{self, Cursor};
use std::path::Path;
use std::thread;

use gltf::Document;
use gltf::image::Source;
use gltf::texture::WrappingMode;
use image::{ImageReader, Limits, RgbaImage};

use crate::LoadError;
use crate::load::{damaged, invalid};
use crate::model::{Texture, Wrap};

/// The glTF extension for WebP pictures.
pub const WEBP: &str = "EXT_texture_webp";
/// What every graphics card of the last ten years can hold.
const MAX_SIDE: u32 = 8192;
/// For all textures of a model together: one gigabyte of memory.
const MAX_PIXELS: u64 = 4 * 8192 * 8192;
/// Pictures that are decoded at the same time.
const AT_ONCE: usize = 4;

/// The textures a model needs.
#[derive(Default)]
pub struct Textures {
    wanted: Vec<Wanted>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Wanted {
    image: usize,
    colour: bool,
    wrap: [Wrap; 2],
}

impl Textures {
    /// The place of a texture in the result of [`Textures::decode`]. `colour` says whether it
    /// holds colours for the eye; the same picture can be asked for in both ways.
    pub fn index(
        &mut self,
        texture: &gltf::Texture<'_>,
        colour: bool,
        document: &Document,
    ) -> Result<usize, LoadError> {
        let webp = || {
            let source = texture.extension_value(WEBP)?.get("source")?.as_u64()?;
            usize::try_from(source).ok()
        };
        let image = texture.source().map(|image| image.index()).or_else(webp);
        let image = image.filter(|image| *image < document.images().count()).ok_or_else(damaged)?;
        let sampler = texture.sampler();
        let wrap = [sampler.wrap_s(), sampler.wrap_t()].map(|mode| match mode {
            WrappingMode::Repeat => Wrap::Repeat,
            WrappingMode::MirroredRepeat => Wrap::Mirror,
            WrappingMode::ClampToEdge => Wrap::Clamp,
        });
        let wanted = Wanted { image, colour, wrap };
        Ok(self.wanted.iter().position(|known| *known == wanted).unwrap_or_else(|| {
            self.wanted.push(wanted);
            self.wanted.len() - 1
        }))
    }

    pub fn decode(self, document: &Document, blob: &[u8]) -> Result<Vec<Texture>, LoadError> {
        let mut encoded = Vec::new();
        let mut pixels = 0;
        for wanted in &self.wanted {
            let bytes = bytes(document, wanted.image, blob)?;
            // Only the first bytes are read here, before any memory is spent on a picture.
            let (width, height) = dimensions(bytes)?;
            pixels += u64::from(width) * u64::from(height);
            if pixels > MAX_PIXELS {
                return Err(invalid("its textures are too large together"));
            }
            encoded.push(bytes);
        }

        let mut textures = Vec::new();
        for (wanted, encoded) in self.wanted.chunks(AT_ONCE).zip(encoded.chunks(AT_ONCE)) {
            let decoded: Vec<Result<RgbaImage, LoadError>> = thread::scope(|scope| {
                let running: Vec<_> =
                    encoded.iter().map(|bytes| scope.spawn(|| decode(bytes))).collect();
                running
                    .into_iter()
                    .map(|thread| thread.join().unwrap_or_else(|_| Err(unreadable())))
                    .collect()
            });
            for (wanted, pixels) in wanted.iter().zip(decoded) {
                textures.push(Texture {
                    pixels: pixels?,
                    colour: wanted.colour,
                    wrap: wanted.wrap,
                });
            }
        }
        Ok(textures)
    }
}

/// Reads a picture that has a file of its own. What is wrong with it is told with its name.
pub fn file(path: &Path, colour: bool) -> Result<Texture, LoadError> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let bytes = std::fs::read(path)
        .map_err(|problem| io::Error::new(problem.kind(), format!("{name}: {problem}")))?;
    // The decoders are not ours; one that gives up in the hard way only costs this picture.
    let decoded = std::panic::catch_unwind(|| {
        let (width, height) = dimensions(&bytes)?;
        if width == 0 || height == 0 { Err(unreadable()) } else { decode(&bytes) }
    });
    let pixels =
        decoded.unwrap_or_else(|_| Err(unreadable())).map_err(|problem| match problem {
            LoadError::Invalid(_) => LoadError::Invalid(format!(
                "the picture {name} is damaged, of an unknown kind or larger than 8192 pixels"
            )),
            problem => problem,
        })?;
    Ok(Texture { pixels, colour, wrap: [Wrap::Repeat; 2] })
}

fn unreadable() -> LoadError {
    invalid("one of its textures is damaged or of an unknown kind. PNG, JPEG and WebP work")
}

fn bytes<'a>(document: &Document, image: usize, blob: &'a [u8]) -> Result<&'a [u8], LoadError> {
    let image = document.images().nth(image).ok_or_else(damaged)?;
    let Source::View { view, .. } = image.source() else {
        return Err(invalid(
            "it keeps its textures in other files. Only a GLB that contains everything works",
        ));
    };
    if !matches!(view.buffer().source(), gltf::buffer::Source::Bin) || view.buffer().index() != 0 {
        return Err(damaged());
    }
    let end = view.offset().checked_add(view.length()).ok_or_else(damaged)?;
    blob.get(view.offset()..end).ok_or_else(damaged)
}

fn reader(bytes: &[u8]) -> Result<ImageReader<Cursor<&[u8]>>, LoadError> {
    ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|_| unreadable())
}

fn dimensions(bytes: &[u8]) -> Result<(u32, u32), LoadError> {
    let mut header = reader(bytes)?;
    header.no_limits();
    let (width, height) = header.into_dimensions().map_err(|_| unreadable())?;
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(invalid("one of its textures is larger than 8192 pixels"));
    }
    Ok((width, height))
}

fn decode(bytes: &[u8]) -> Result<RgbaImage, LoadError> {
    // The size was checked before; the decoder is held to it as well.
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_PIXELS * 4);
    let mut reader = reader(bytes)?;
    reader.limits(limits);
    Ok(reader.decode().map_err(|_| unreadable())?.into_rgba8())
}
