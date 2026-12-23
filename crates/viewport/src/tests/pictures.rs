//! Pictures of models made here, taken without a window. Where no graphics driver is found
//! these tests say so and pass.

use std::thread;

use image::{ImageFormat, Rgba, RgbaImage};

use super::{Glb, Shape, ball, block, filled, plain_ball, wall};
use crate::{Camera, Model, Shading, Side, View, picture};

pub const SIZE: (u32, u32) = (256, 256);

pub fn front() -> Camera {
    Camera::default().looking_from(Side::Front)
}

/// Without the ground, which would be part of every comparison.
pub fn plain(shading: Shading) -> View {
    View { shading, grid: false, ..View::default() }
}

pub fn taken(model: &Model, camera: Camera, view: View) -> Option<RgbaImage> {
    let taken = picture(model, camera, view, SIZE);
    if taken.is_none() {
        eprintln!("skipped: no graphics driver for pictures");
    }
    taken
}

/// The mean difference per channel, from 0 to 255.
pub fn difference(one: &RgbaImage, other: &RgbaImage) -> f32 {
    assert_eq!(one.dimensions(), other.dimensions());
    let sum: u64 = one.iter().zip(other.iter()).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
    sum as f32 / one.len() as f32
}

fn brightness(pixel: &Rgba<u8>) -> u32 {
    pixel.0[..3].iter().map(|channel| u32::from(*channel)).sum::<u32>() / 3
}

pub fn close(pixel: &Rgba<u8>, wanted: [u8; 3], by: u8) -> bool {
    pixel.0[..3].iter().zip(wanted).all(|(channel, wanted)| channel.abs_diff(wanted) <= by)
}

/// A wall with a texture of four differently coloured quarters and a relief that tilts every
/// quarter another way.
fn painted_wall(shape: Shape) -> Model {
    let mut colours = RgbaImage::new(64, 64);
    let mut relief = RgbaImage::new(64, 64);
    for (x, y, pixel) in colours.enumerate_pixels_mut() {
        *pixel = match (x < 32, y < 32) {
            (true, true) => Rgba([200, 30, 30, 255]),
            (false, true) => Rgba([30, 200, 30, 255]),
            (true, false) => Rgba([30, 30, 200, 255]),
            (false, false) => Rgba([200, 200, 30, 255]),
        };
    }
    for (x, y, pixel) in relief.enumerate_pixels_mut() {
        // Left half: tilted to the right. Upper half: tilted upwards.
        let red = if x < 32 { 200 } else { 128 };
        let green = if y < 32 { 200 } else { 128 };
        *pixel = Rgba([red, green, 230, 255]);
    }
    let mut glb = Glb::default();
    let colours = glb.texture(&colours, ImageFormat::Png);
    let relief = glb.texture(&relief, ImageFormat::Png);
    glb.materials.push(format!(
        r#"{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":{colours}}}}},"normalTexture":{{"index":{relief}}},"doubleSided":true}}"#
    ));
    glb.mesh("wall", &shape, Some(0), "");
    glb.model()
}

#[test]
fn the_inside_is_only_shown_if_the_file_wants_it() {
    let seen = |both_sides: bool, side: Side| {
        let mut glb = Glb::default();
        glb.materials.push(format!(r#"{{"doubleSided":{both_sides}}}"#));
        glb.mesh("wall", &wall(), Some(0), "");
        let camera = Camera::default().looking_from(side);
        let picture = taken(&glb.model(), camera, plain(Shading::Lit))?;
        Some(picture.get_pixel(SIZE.0 / 2, SIZE.1 / 2).0[3] == 255)
    };
    let Some(front) = seen(false, Side::Front) else { return };
    assert!(front, "the outside is missing");
    assert_eq!(seen(false, Side::Back), Some(false), "the inside covers what is behind it");
    assert_eq!(seen(true, Side::Back), Some(true), "the inside is missing");
}

#[test]
fn a_picture_shows_the_model_on_a_clear_background() {
    let model = plain_ball([0.8, 0.8, 0.8], 0.0, 0.5);
    let Some(picture) = taken(&model, front(), plain(Shading::Colour)) else { return };
    assert_eq!(picture.dimensions(), SIZE);
    for (x, y) in [(0, 0), (255, 0), (0, 255), (255, 255), (128, 2)] {
        assert_eq!(picture.get_pixel(x, y).0, [0, 0, 0, 0], "at {x}, {y}");
    }
    // The fitted ball fills most of the picture: a disc that nearly touches the borders.
    let covered = picture.pixels().filter(|pixel| pixel.0[3] == 255).count() as f32;
    let share = covered / (SIZE.0 * SIZE.1) as f32;
    assert!((0.6..0.78).contains(&share), "{share}");
    assert!(
        close(picture.get_pixel(128, 128), [231, 231, 231], 2),
        "{:?}",
        picture.get_pixel(128, 128)
    );

    // The border of the ball is smooth, and the half covered pixels keep the colour of the
    // ball instead of going dark: the background is clear, not black.
    let border: Vec<&Rgba<u8>> =
        picture.pixels().filter(|pixel| (1..255).contains(&pixel.0[3])).collect();
    assert!(border.len() > 300, "{}", border.len());
    let steps: std::collections::HashSet<u8> = border.iter().map(|pixel| pixel.0[3]).collect();
    assert!(steps.len() > 16, "only {} steps of coverage", steps.len());
    for pixel in border.iter().filter(|pixel| pixel.0[3] > 40) {
        assert!(close(pixel, [231, 231, 231], 12), "{pixel:?}");
    }
}

#[test]
fn every_shading_shows_something_else() {
    let mut glb = Glb::default();
    let mut colours = filled(64, 64, [200, 100, 50]);
    for (x, _, pixel) in colours.enumerate_pixels_mut().filter(|(x, y, _)| (x / 8 + y / 8) % 2 == 0)
    {
        *pixel = Rgba([40, (x * 3) as u8, 160, 255]);
    }
    let colours = glb.texture(&colours, ImageFormat::Png);
    // Occlusion, roughness and metal in red, green and blue.
    let surface = glb.texture(&filled(4, 4, [255, 90, 220]), ImageFormat::Png);
    let relief = glb.texture(&filled(4, 4, [150, 110, 240]), ImageFormat::Png);
    glb.materials.push(format!(
        r#"{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":{colours}}},
            "metallicRoughnessTexture":{{"index":{surface}}}}},"normalTexture":{{"index":{relief}}}}}"#
    ));
    glb.mesh("ball", &ball(32), Some(0), "");
    let model = glb.model();

    let all = [
        Shading::Lit,
        Shading::Clay,
        Shading::Colour,
        Shading::Normals,
        Shading::Roughness,
        Shading::Metallic,
        Shading::Uv,
    ];
    let mut pictures = Vec::new();
    for shading in all {
        let Some(picture) = taken(&model, front(), plain(shading)) else { return };
        let shown = picture.pixels().filter(|pixel| pixel.0[3] > 0).count();
        assert!(shown > 20_000, "{shading:?} shows only {shown} pixels");
        pictures.push((shading, picture));
    }
    for (index, (shading, picture)) in pictures.iter().enumerate() {
        for (other_shading, other) in &pictures[index + 1..] {
            let difference = difference(picture, other);
            assert!(
                difference > 4.0,
                "{shading:?} and {other_shading:?} differ by only {difference}"
            );
        }
    }

    // The measurements are shown as they are stored, without light or tone curve.
    let middle = |shading: Shading| {
        *pictures.iter().find(|(of, _)| *of == shading).unwrap().1.get_pixel(128, 128)
    };
    assert!(
        close(&middle(Shading::Roughness), [90, 90, 90], 2),
        "{:?}",
        middle(Shading::Roughness)
    );
    assert!(
        close(&middle(Shading::Metallic), [220, 220, 220], 2),
        "{:?}",
        middle(Shading::Metallic)
    );
    // Clay ignores the colours: it is grey everywhere.
    let clay = &pictures[1].1;
    assert!(clay.pixels().all(|pixel| pixel.0[0].abs_diff(pixel.0[2]) < 6));
}

#[test]
fn textures_are_upright_and_keep_their_colours() {
    let model = painted_wall(wall());
    let Some(picture) = taken(&model, front(), plain(Shading::Colour)) else { return };
    // The wall is a square in the middle; its quarters are where the texture has them.
    for (at, wanted) in [
        ((100, 100), [200, 30, 30]),
        ((156, 100), [30, 200, 30]),
        ((100, 156), [30, 30, 200]),
        ((156, 156), [200, 200, 30]),
    ] {
        let pixel = picture.get_pixel(at.0, at.1);
        assert!(close(pixel, wanted, 2), "{pixel:?} at {at:?} instead of {wanted:?}");
    }
    // From behind, a wall is seen mirrored.
    let Some(behind) =
        taken(&model, Camera::default().looking_from(Side::Back), plain(Shading::Colour))
    else {
        return;
    };
    assert!(
        close(behind.get_pixel(156, 100), [200, 30, 30], 2),
        "{:?}",
        behind.get_pixel(156, 100)
    );

    // The flat view shows the whole texture the same way round.
    let Some(flat) = taken(&model, front(), plain(Shading::Uv)) else { return };
    for (at, wanted) in
        [((90, 50), [200, 30, 30]), ((200, 70), [30, 200, 30]), ((50, 180), [30, 30, 200])]
    {
        let pixel = flat.get_pixel(at.0, at.1);
        assert!(close(pixel, wanted, 2), "{pixel:?} at {at:?} instead of {wanted:?}");
    }
    // And the outlines of the two triangles on it: their common side runs through the red
    // quarter from corner to corner.
    assert!((85..95).any(|x| !close(flat.get_pixel(x, 90), [200, 30, 30], 20)));
}

#[test]
fn the_relief_of_a_normal_texture_tilts_the_right_way() {
    // In glTF red tilts the surface towards the right of the texture and green towards
    // its top. The wall has no tangents in its file, so this also checks the computed ones.
    let Some(picture) = taken(&painted_wall(wall()), front(), plain(Shading::Normals)) else {
        return;
    };
    let tilt = |x: u32, y: u32| {
        let pixel = picture.get_pixel(x, y);
        [i32::from(pixel.0[0]) - 128, i32::from(pixel.0[1]) - 128, i32::from(pixel.0[2]) - 128]
    };
    let (upper_left, upper_right, lower_left, lower_right) =
        (tilt(100, 100), tilt(156, 100), tilt(100, 156), tilt(156, 156));
    assert!(upper_left[0] > 40 && upper_left[1] > 40, "{upper_left:?}");
    assert!(upper_right[0].abs() < 6 && upper_right[1] > 40, "{upper_right:?}");
    assert!(lower_left[0] > 40 && lower_left[1].abs() < 6, "{lower_left:?}");
    assert!(
        lower_right[0].abs() < 6 && lower_right[1].abs() < 6 && lower_right[2] > 110,
        "{lower_right:?}"
    );

    // A wall whose texture is laid on mirrored: left and right of the texture change places,
    // and so does the direction that red tilts to. Up stays up.
    let mut mirrored = wall();
    for uv in &mut mirrored.uvs {
        uv[0] = 1.0 - uv[0];
    }
    let Some(picture) = taken(&painted_wall(mirrored), front(), plain(Shading::Normals)) else {
        return;
    };
    let pixel = picture.get_pixel(156, 100);
    let upper_right = [i32::from(pixel.0[0]) - 128, i32::from(pixel.0[1]) - 128];
    assert!(upper_right[0] < -40 && upper_right[1] > 40, "{upper_right:?}");
}

#[test]
fn a_metal_ball_reflects_the_lights() {
    let metal = plain_ball([0.95, 0.95, 0.95], 1.0, 0.12);
    let chalk = plain_ball([0.95, 0.95, 0.95], 0.0, 1.0);
    let Some(metal) = taken(&metal, front(), plain(Shading::Lit)) else { return };
    let Some(chalk) = taken(&chalk, front(), plain(Shading::Lit)) else { return };

    let range = |picture: &RgbaImage| {
        let solid = picture.pixels().filter(|pixel| pixel.0[3] == 255).map(brightness);
        solid.fold((255, 0), |(darkest, brightest), value| {
            (darkest.min(value), brightest.max(value))
        })
    };
    let ((metal_dark, metal_bright), (chalk_dark, chalk_bright)) = (range(&metal), range(&chalk));
    // Polished metal shows the lamps and the dark parts of the room side by side; chalk
    // only ever changes softly.
    assert!(
        metal_bright > 235 && metal_dark + 120 < metal_bright,
        "metal from {metal_dark} to {metal_bright}"
    );
    assert!(
        chalk_bright < 250 && chalk_dark + 100 > chalk_bright,
        "chalk from {chalk_dark} to {chalk_bright}"
    );
    let steepest = |picture: &RgbaImage| {
        let pairs = (60..196).flat_map(|y| (60..195).map(move |x| (x, y)));
        pairs
            .map(|(x, y)| {
                brightness(picture.get_pixel(x, y))
                    .abs_diff(brightness(picture.get_pixel(x + 1, y)))
            })
            .max()
            .unwrap()
    };
    assert!(
        steepest(&metal) > 25 && steepest(&chalk) < 12,
        "{} and {}",
        steepest(&metal),
        steepest(&chalk)
    );
    // Grey metal reflects grey lamps without a tint.
    assert!(metal.pixels().all(|pixel| pixel.0[0].abs_diff(pixel.0[2]) < 8));
}

/// Where the brightest part of the picture lies, from -1 at the left to 1 at the right.
fn bright_side(picture: &RgbaImage) -> f32 {
    let (mut sum, mut weight) = (0.0, 0.0);
    for (x, _, pixel) in picture.enumerate_pixels().filter(|(_, _, pixel)| pixel.0[3] == 255) {
        let light = (brightness(pixel) as f32 / 255.0).powi(4);
        sum += light * (x as f32 / 127.5 - 1.0);
        weight += light;
    }
    sum / weight
}

#[test]
fn the_main_light_can_be_turned_and_stays_with_the_viewer() {
    let model = plain_ball([0.8, 0.8, 0.8], 0.0, 0.6);
    let lit =
        |camera: Camera, light: f32| taken(&model, camera, View { light, ..plain(Shading::Lit) });
    let Some(from_the_left) = lit(front(), 0.0) else { return };
    let Some(from_the_right) = lit(front(), 90.0) else { return };
    assert!(bright_side(&from_the_left) < -0.02, "{}", bright_side(&from_the_left));
    assert!(bright_side(&from_the_right) > 0.05, "{}", bright_side(&from_the_right));
    // The upper half is brighter than the lower one.
    let half = |rows: std::ops::Range<u32>| {
        let rows = rows.flat_map(|y| (0..256).map(move |x| (x, y)));
        rows.map(|(x, y)| brightness(from_the_left.get_pixel(x, y))).sum::<u32>()
    };
    assert!(half(0..128) > half(128..256) * 11 / 10);

    // Walking around a ball changes nothing: the lights come along.
    let Some(from_behind) = lit(Camera::default().looking_from(Side::Back), 0.0) else { return };
    let moved = difference(&from_the_left, &from_behind);
    assert!(moved < 0.5, "{moved}");
}

#[test]
fn the_model_throws_a_shadow_on_the_ground_and_on_itself() {
    let mut glb = Glb::default();
    let material = glb.material([0.5, 0.5, 0.5], 0.0, 0.7);
    glb.mesh("ball", &ball(32), Some(material), "");
    // A plate under the ball, large enough to catch its shadow.
    glb.mesh("plate", &block([3.0, 0.05, 3.0]).moved([0.0, -0.55, 0.0]), Some(material), "");
    let with_ball = glb.model();
    let mut glb = Glb::default();
    let material = glb.material([0.5, 0.5, 0.5], 0.0, 0.7);
    glb.mesh(
        "ball",
        &ball(4).moved([0.0, 40.0, 0.0]),
        Some(material),
        r#""scale":[0.001,0.001,0.001],"#,
    );
    glb.mesh("plate", &block([3.0, 0.05, 3.0]).moved([0.0, -0.55, 0.0]), Some(material), "");
    let alone = glb.model();

    let above = Camera::default().looking_from(Side::Top);
    let Some(shadowed) = taken(&with_ball, above, plain(Shading::Lit)) else { return };
    let Some(open) = taken(&alone, above, plain(Shading::Lit)) else { return };
    // The light comes from the upper left of the viewer, so the shadow falls to the right
    // of the ball, which lies in the middle of the picture.
    let plate = (60..196u32).flat_map(|y| (60..196u32).map(move |x| (x, y)));
    let darker: Vec<(u32, u32)> = plate
        .filter(|(x, y)| x.abs_diff(128).pow(2) + y.abs_diff(128).pow(2) > 34 * 34)
        .filter(|(x, y)| {
            brightness(shadowed.get_pixel(*x, *y)) + 20 < brightness(open.get_pixel(*x, *y))
        })
        .collect();
    assert!(darker.len() > 400, "{} pixels of shadow", darker.len());
    let middle = darker.iter().map(|(x, _)| *x).sum::<u32>() / darker.len() as u32;
    assert!(middle > 140, "the shadow lies around {middle}");

    // The ground itself is clear, with a soft shadow on it.
    let ball = plain_ball([0.8, 0.8, 0.8], 0.0, 0.7);
    let Some(picture) = taken(&ball, Camera::default(), plain(Shading::Lit)) else { return };
    let shadow = picture
        .pixels()
        .filter(|pixel| (30..200).contains(&pixel.0[3]) && brightness(pixel) < 10)
        .count();
    assert!(shadow > 500, "{shadow} pixels of shadow");
    let Some(unlit) = taken(&ball, Camera::default(), plain(Shading::Colour)) else { return };
    assert!(unlit.pixels().all(|pixel| pixel.0[3] == 0 || brightness(pixel) > 100));
}

#[test]
fn levels_overlays_and_the_ground_change_the_picture() {
    let mut glb = Glb::default();
    let material = glb.material([0.6, 0.5, 0.4], 0.0, 0.6);
    glb.mesh("rock_LOD0", &ball(32), Some(material), "");
    glb.mesh("rock_LOD1", &ball(3), Some(material), "");
    glb.mesh("rock_COL_00", &block([0.9, 0.9, 0.9]), None, "");
    let model = glb.model();
    let triangles: Vec<usize> = model.levels().iter().map(|level| level.triangles).collect();
    assert_eq!(triangles, [4096, 36]);

    let camera = Camera::default();
    let shown = |view: View| taken(&model, camera, View { grid: false, ..view });
    let Some(fine) = shown(View::default()) else { return };
    let Some(coarse) = shown(View { level: 1, ..View::default() }) else { return };
    let Some(beyond) = shown(View { level: 7, ..View::default() }) else { return };
    assert!(difference(&fine, &coarse) > 2.0, "{}", difference(&fine, &coarse));
    assert_eq!(coarse, beyond);
    // The coarse ball has corners: it covers less of the picture.
    let covered = |picture: &RgbaImage| picture.pixels().filter(|pixel| pixel.0[3] == 255).count();
    assert!(covered(&coarse) * 100 < covered(&fine) * 97);

    let Some(wires) = shown(View { wireframe: true, level: 1, ..View::default() }) else { return };
    let Some(hulls) = shown(View { collision: true, ..View::default() }) else { return };
    let Some(ground) = taken(&model, camera, View::default()) else { return };
    for (name, picture) in
        [("wireframe", &wires), ("collision shapes", &hulls), ("ground", &ground)]
    {
        let base = if name == "wireframe" { &coarse } else { &fine };
        let difference = difference(base, picture);
        assert!(difference > 0.5, "the {name} changed the picture by only {difference}");
    }
    // The hull is coloured, the model under it is not.
    let coloured = |picture: &RgbaImage| {
        picture
            .pixels()
            .filter(|pixel| {
                pixel.0[..3].iter().max().unwrap() - pixel.0[..3].iter().min().unwrap() > 60
            })
            .count()
    };
    assert!(
        coloured(&hulls) > coloured(&fine) + 2000,
        "{} and {}",
        coloured(&hulls),
        coloured(&fine)
    );
}

#[test]
fn pictures_of_any_size_come_from_any_thread() {
    let model = plain_ball([0.8, 0.4, 0.2], 0.0, 0.5);
    let Some(first) = taken(&model, front(), plain(Shading::Lit)) else { return };
    let others: Vec<RgbaImage> = thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| picture(&model, front(), plain(Shading::Lit), SIZE).unwrap()))
            .collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    });
    assert!(others.iter().all(|other| *other == first));

    for size in [(1, 1), (640, 3), (3, 640), (2500, 1200)] {
        let picture = picture(&model, front(), plain(Shading::Lit), size).unwrap();
        assert_eq!(picture.dimensions(), size);
        assert!(picture.pixels().any(|pixel| pixel.0[3] > 100), "{size:?} is empty");
    }
    // Nothing is a picture of one pixel, and too much is as large as the card allows.
    assert_eq!(picture(&model, front(), plain(Shading::Lit), (0, 0)).unwrap().dimensions(), (1, 1));
    let widest = picture(&model, front(), plain(Shading::Lit), (u32::MAX, 2)).unwrap();
    assert!(widest.width() >= 2048 && widest.height() == 2);
}

#[test]
fn a_model_of_the_engine_is_shown() {
    let Some(model) = super::load::sample("chest.glb") else { return };
    let Some(picture) = taken(&model, Camera::default(), View::default()) else { return };
    let solid: Vec<&Rgba<u8>> = picture.pixels().filter(|pixel| pixel.0[3] == 255).collect();
    assert!(solid.len() > 15_000, "{}", solid.len());
    // Brown wood: more red than blue, neither black nor burnt out.
    let mean = |channel: usize| {
        solid.iter().map(|pixel| u32::from(pixel.0[channel])).sum::<u32>() / solid.len() as u32
    };
    assert!(
        mean(0) > mean(2) + 20 && (50..200).contains(&mean(0)),
        "{} {} {}",
        mean(0),
        mean(1),
        mean(2)
    );
}
