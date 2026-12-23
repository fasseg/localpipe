//! Pictures for the demo: invented landscapes, and changes to them that look like what the real
//! tools do.

use std::io::Cursor;
use std::path::Path;

use anyhow::Context;
use image::imageops::FilterType;
use image::{GrayImage, ImageFormat, Luma, Rgb, RgbImage};
use lp_core::Job;

use super::figure::Thing;
use crate::state::made::Made;
use crate::state::studio::prepare::Kind;
use crate::state::workflow::{Task, Use};

pub fn encode(image: &RgbImage, format: ImageFormat) -> image::ImageResult<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format)?;
    Ok(bytes.into_inner())
}

/// Misty hills under a low sun. `noise` from 1 to 0 imitates an unfinished image.
pub fn scene(seed: u32, width: u32, height: u32, noise: f32) -> RgbImage {
    let random = |n: u32| {
        let mut x = seed.wrapping_mul(0x9e37_79b9) ^ n.wrapping_mul(0x85eb_ca6b);
        x = (x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d);
        x = (x ^ (x >> 12)).wrapping_mul(0x297a_2d39);
        (x ^ (x >> 15)) as f32 / u32::MAX as f32
    };
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
        let t = t.clamp(0.0, 1.0);
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    };
    const PALETTES: [([f32; 3], [f32; 3], [f32; 3]); 5] = [
        ([0.16, 0.24, 0.42], [0.96, 0.66, 0.44], [0.10, 0.13, 0.20]),
        ([0.28, 0.46, 0.66], [0.93, 0.89, 0.80], [0.12, 0.24, 0.22]),
        ([0.12, 0.12, 0.28], [0.78, 0.42, 0.52], [0.07, 0.07, 0.15]),
        ([0.40, 0.52, 0.56], [0.95, 0.84, 0.62], [0.20, 0.20, 0.15]),
        ([0.07, 0.16, 0.26], [0.42, 0.70, 0.74], [0.03, 0.09, 0.13]),
    ];
    let (high, low, ground) = PALETTES[(random(1) * 4.99) as usize];
    let sun = (0.2 + 0.6 * random(2), 0.32 + 0.18 * random(3));
    let ridges: [(f32, [f32; 4]); 5] = std::array::from_fn(|i| {
        let n = 10 + 4 * i as u32;
        let base = 0.52 + 0.1 * i as f32;
        (
            base,
            [
                random(n) * 6.3,
                2.0 + 3.0 * random(n + 1),
                random(n + 2) * 6.3,
                8.0 + 6.0 * random(n + 3),
            ],
        )
    });
    let aspect = width as f32 / height as f32;

    RgbImage::from_fn(width.max(1), height.max(1), |px, py| {
        let (x, y) = (px as f32 / width as f32, py as f32 / height as f32);
        let mut pixel: [f32; 3] = mix(high, low, y * 1.7);
        let distance = ((x - sun.0) * aspect).hypot(y - sun.1);
        let glow = (-distance * 5.0).exp() * 0.8 + if distance < 0.045 { 0.6 } else { 0.0 };
        pixel = mix(pixel, [1.0, 0.95, 0.84], glow);
        for (i, (base, [a, f, b, g])) in ridges.iter().enumerate() {
            let ridge = base
                - 0.06 * (x * f + a).sin()
                - 0.018 * (x * g + b).sin()
                - 0.004 * (x * 67.0 + a).sin();
            if y > ridge {
                let haze = (1.0 - (i as f32 + 1.0) / 5.0) * 0.75 + (y - ridge) * 0.5;
                pixel = mix(ground, low, haze.min(0.85));
            }
        }
        let grain = random(px.wrapping_mul(7919) ^ py.wrapping_mul(104_729)) - 0.5;
        Rgb(pixel.map(|c| {
            let c = c + (0.5 - c) * noise * 0.7 + grain * (0.02 + noise * 0.5);
            (c.clamp(0.0, 1.0) * 255.0) as u8
        }))
    })
}

/// What a picture without a starting picture shows. `noise` as in [`scene`].
pub fn draft(job: &Job, seed: u32, (width, height): (u32, u32), noise: f32) -> RgbImage {
    match Kind::of_preset(job.spec.preset.as_deref()) {
        Some(kind) => Thing::new(Some(kind), seed).picture(width, height, noise),
        None => scene(seed, width, height, noise),
    }
}

fn mix(a: &Rgb<u8>, b: &Rgb<u8>, share: f32) -> Rgb<u8> {
    Rgb(std::array::from_fn(|i| {
        let (a, b) = (f32::from(a.0[i]), f32::from(b.0[i]));
        (a + (b - a) * share).round() as u8
    }))
}

/// Dark lines where the brightness changes.
fn outline(image: &RgbImage) -> GrayImage {
    let gray = image::imageops::grayscale(image);
    GrayImage::from_fn(gray.width(), gray.height(), |x, y| {
        let at = |x: u32, y: u32| {
            f32::from(gray.get_pixel(x.min(gray.width() - 1), y.min(gray.height() - 1)).0[0])
        };
        let change = (at(x + 2, y) - at(x, y)).abs() + (at(x, y + 2) - at(x, y)).abs();
        Luma([(change * 6.0).min(255.0) as u8])
    })
}

pub struct Painting {
    pub image: RgbImage,
    /// What was found in the starting picture, for example its depth.
    pub guide: Option<RgbImage>,
}

/// The finished picture of a job. Starting pictures are read from `library`.
pub fn paint(job: &Job, library: &Path) -> anyhow::Result<Painting> {
    let made = Made::of(job).context("not an image job")?;
    let ((width, height), seed) = (made.size(), made.seed() as u32);
    let open = |path: &str| -> anyhow::Result<RgbImage> {
        let image = image::open(library.join(path))?;
        Ok(image.resize_exact(width, height, FilterType::Triangle).into_rgb8())
    };
    let Some(first) = made.sources().first().copied() else {
        return Ok(Painting { image: draft(job, seed, (width, height), 0.0), guide: None });
    };
    let mut image = open(first)?;
    let mut guide = None;
    match made.task {
        Task::Text | Task::Upscale => {}
        Task::With(Use::Change) => {
            let share = made.number("strength").unwrap_or(0.6) as f32;
            let other = scene(seed, width, height, 0.0);
            for (pixel, new) in image.pixels_mut().zip(other.pixels()) {
                *pixel = mix(pixel, new, share * 0.8);
            }
        }
        Task::With(Use::Repaint) => {
            let mask = open(made.text("mask").unwrap_or_default())?;
            let other = scene(seed, width, height, 0.0);
            for ((pixel, new), mask) in image.pixels_mut().zip(other.pixels()).zip(mask.pixels()) {
                *pixel = mix(pixel, new, f32::from(mask.0[0]) / 255.0);
            }
        }
        Task::With(Use::Edit) => {
            let tints = [[70, 110, 190], [200, 120, 60], [90, 170, 120], [170, 90, 160]];
            let tint = Rgb(tints[seed as usize % tints.len()]);
            for pixel in image.pixels_mut() {
                *pixel = mix(pixel, &tint, 0.35);
            }
        }
        Task::With(Use::Pose | Use::Depth | Use::Outline) => {
            let found = if made.task == Task::With(Use::Depth) {
                image::imageops::blur(&image::imageops::grayscale(&image), 6.0)
            } else {
                outline(&image)
            };
            let other = scene(seed, width, height, 0.0);
            for ((pixel, new), line) in image.pixels_mut().zip(other.pixels()).zip(found.pixels()) {
                *pixel = mix(new, &Rgb([20, 20, 24]), f32::from(line.0[0]) / 400.0);
            }
            guide = Some(image::DynamicImage::from(found).into_rgb8());
        }
    }
    Ok(Painting { image, guide })
}
