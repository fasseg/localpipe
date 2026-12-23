//! Invented textures for the demo, and the maps of any texture.

use std::f32::consts::TAU;

use image::imageops::{self, FilterType};
use image::{GrayImage, Luma, Rgb, RgbImage};
use lp_core::material::{Look, Metal};

use crate::state::materials::texture::Kind;

/// Smaller than the real ones, so that nobody has to wait.
pub const SIDE: u32 = 512;

/// Stones, boards or plates: how many there are to the right and down, and whether every second
/// row is shifted by a half. None for surfaces without gaps.
fn blocks(kind: Kind) -> Option<(f32, f32, bool)> {
    match kind {
        Kind::Ground => Some((6.0, 6.0, true)),
        Kind::Wall => Some((4.0, 10.0, true)),
        Kind::Wood => Some((1.0, 6.0, false)),
        Kind::Metal => Some((2.0, 2.0, false)),
        Kind::Fabric | Kind::Rock => None,
    }
}

fn colour(kind: Kind) -> [f32; 3] {
    match kind {
        Kind::Ground => [134.0, 132.0, 124.0],
        Kind::Wall => [164.0, 82.0, 58.0],
        Kind::Wood => [150.0, 108.0, 70.0],
        Kind::Metal => [142.0, 146.0, 150.0],
        Kind::Fabric => [120.0, 128.0, 140.0],
        Kind::Rock => [128.0, 122.0, 116.0],
    }
}

/// A texture whose edges fit together: everything in it repeats a whole number of times.
pub fn texture(kind: Kind, seed: u32) -> RgbImage {
    let random = |n: u32| {
        let mut x = seed.wrapping_mul(0x9e37_79b9) ^ n.wrapping_mul(0x85eb_ca6b);
        x = (x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d);
        (x ^ (x >> 13)) as f32 / u32::MAX as f32
    };
    let waves: [(f32, f32, f32); 12] = std::array::from_fn(|i| {
        let n = 3 * i as u32 + 40;
        let most = 3.0 + 3.0 * i as f32;
        let along = if kind == Kind::Wood { 1.0 } else { most };
        ((random(n) * along).ceil(), (random(n + 1) * most).ceil(), random(n + 2) * TAU)
    });
    let base = colour(kind);
    RgbImage::from_fn(SIDE, SIDE, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / SIDE as f32, (y as f32 + 0.5) / SIDE as f32);
        let grain: f32 =
            waves.iter().map(|(a, b, start)| ((a * u + b * v) * TAU + start).sin()).sum();
        let mut light = 1.0 + grain * 0.02;
        if let Some((columns, rows, shifted)) = blocks(kind) {
            let row = (v * rows).floor();
            let shift = if shifted && row as u32 % 2 == 1 { 0.5 } else { 0.0 };
            let column = (u * columns + shift).rem_euclid(columns);
            light += (random(row as u32 * 31 + column as u32) - 0.5) * 0.3;
            let from_edge = |at: f32, size: f32| (0.5 - (at.fract() - 0.5).abs()) * size;
            let gap = from_edge(column, 1.0 / columns).min(from_edge(v * rows, 1.0 / rows));
            light *= (0.35 + gap * 90.0).min(1.0);
        }
        Rgb(base.map(|c| (c * light).clamp(0.0, 255.0) as u8))
    })
}

/// The square in the middle of a photo.
pub fn square(photo: &RgbImage) -> RgbImage {
    let side = photo.width().min(photo.height());
    let corner = ((photo.width() - side) / 2, (photo.height() - side) / 2);
    let square = imageops::crop_imm(photo, corner.0, corner.1, side, side).to_image();
    imageops::resize(&square, SIDE, SIDE, FilterType::Triangle)
}

pub struct Maps {
    pub base_color: RgbImage,
    pub normal: RgbImage,
    pub height: GrayImage,
    pub roughness: GrayImage,
    pub occlusion: GrayImage,
}

/// Takes what is bright for high.
pub fn maps(texture: RgbImage, scale: u32) -> Maps {
    let (width, height) = (texture.width() * scale, texture.height() * scale);
    let texture = imageops::resize(&texture, width, height, FilterType::Triangle);
    let high = imageops::fast_blur(&imageops::grayscale(&texture), 1.5 * scale as f32);
    let at = |x: u32, y: u32| f32::from(high.get_pixel(x % width, y % height).0[0]) / 255.0;
    let normal = RgbImage::from_fn(width, height, |x, y| {
        let right = at(x + 1, y) - at(x + width - 1, y);
        let down = at(x, y + 1) - at(x, y + height - 1);
        direction([-right * 5.0 / scale as f32, down * 5.0 / scale as f32, 1.0])
    });
    let roughness =
        GrayImage::from_fn(width, height, |x, y| Luma([(235.0 - at(x, y) * 90.0) as u8]));
    let occlusion =
        GrayImage::from_fn(width, height, |x, y| Luma([((at(x, y) * 3.0).min(1.0) * 255.0) as u8]));
    Maps { base_color: texture, normal, height: high, roughness, occlusion }
}

/// A direction as a colour. Green points up.
fn direction([x, y, z]: [f32; 3]) -> Rgb<u8> {
    let length = (x * x + y * y + z * z).sqrt();
    Rgb([x, y, z].map(|c| ((c / length * 0.5 + 0.5) * 255.0).round() as u8))
}

/// The normal map and the packed picture of a finished material.
pub fn finish(maps: &Maps, look: Look) -> (RgbImage, RgbImage) {
    let normal = RgbImage::from_fn(maps.normal.width(), maps.normal.height(), |x, y| {
        let [r, g, b] = maps.normal.get_pixel(x, y).0.map(|c| f32::from(c) / 127.5 - 1.0);
        direction([r * look.relief, g * look.relief, b.max(0.01)])
    });
    let orm = RgbImage::from_fn(maps.normal.width(), maps.normal.height(), |x, y| {
        let rough = f32::from(maps.roughness.get_pixel(x, y).0[0]);
        let rough = if look.gloss > 0.0 {
            rough * (1.0 - look.gloss)
        } else {
            rough + (255.0 - rough) * -look.gloss
        };
        let [r, g, b] = maps.base_color.get_pixel(x, y).0;
        let grey = r.max(g).max(b) - r.min(g).min(b) < 40;
        let metal = match look.metal {
            Metal::None => false,
            Metal::All => true,
            Metal::GreyParts => grey,
        };
        Rgb([maps.occlusion.get_pixel(x, y).0[0], rough as u8, if metal { 255 } else { 0 }])
    });
    (normal, orm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edges_of_invented_textures_fit() {
        for kind in Kind::ALL {
            let image = texture(kind, 5);
            let red = |x: u32, y: u32| i32::from(image.get_pixel(x % SIDE, y % SIDE).0[0]);
            let step = |a: (u32, u32), b: (u32, u32)| (red(a.0, a.1) - red(b.0, b.1)).abs();
            // The jump across the edge is no larger than any inside.
            let across = |at: u32| (0..SIDE).map(|y| step((at, y), (at + 1, y))).max().unwrap();
            let largest = (0..SIDE - 1).map(across).max().unwrap();
            assert!(across(SIDE - 1) <= largest, "{kind:?}");
        }
    }

    #[test]
    fn green_points_up() {
        // A bump in the middle: its upper half looks up.
        let bump = RgbImage::from_fn(64, 64, |x, y| {
            let far = (x as f32 - 32.0).hypot(y as f32 - 32.0) / 20.0;
            Rgb([(200.0 * (1.0 - far).max(0.0)) as u8; 3])
        });
        let normal = maps(bump, 1).normal;
        assert!(normal.get_pixel(32, 22).0[1] > 140 && normal.get_pixel(32, 42).0[1] < 115);
        assert!(normal.get_pixel(42, 32).0[0] > 140 && normal.get_pixel(22, 32).0[0] < 115);
    }
}
