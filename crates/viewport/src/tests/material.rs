//! Materials on their bodies: that every side carries the texture the right way round and in its
//! true size, and that the preview shows what the finished files will.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use image::{GrayImage, ImageFormat, Luma, Rgb, RgbImage, RgbaImage};
use lp_core::material::{Look, Metal};

use super::load::corners;
use super::pictures::{SIZE, difference, plain, taken};
use super::{Glb, block, filled};
use crate::math::{Vec3, vec3};
use crate::{Body, Camera, LoadError, MaterialFiles, Model, Shading, Side, SurfaceFiles, View};

const SIDES: [Side; 7] =
    [Side::Corner, Side::Front, Side::Back, Side::Left, Side::Right, Side::Top, Side::Bottom];

/// Pixels along one side of the pictures here.
const PIXELS: u32 = 256;

fn picture_of(pixel: impl Fn(u32, u32) -> [u8; 3]) -> RgbImage {
    RgbImage::from_fn(PIXELS, PIXELS, |x, y| Rgb(pixel(x, y)))
}

fn grey_of(value: impl Fn(u32, u32) -> u8) -> GrayImage {
    GrayImage::from_fn(PIXELS, PIXELS, |x, y| Luma([value(x, y)]))
}

fn separate(folder: &Path, colour: &RgbImage, normal: &RgbImage) -> MaterialFiles {
    let path = |name: &str| folder.join(name);
    colour.save(path("base_color.png")).unwrap();
    normal.save(path("normal.png")).unwrap();
    grey_of(|x, _| (40 + x / 2) as u8).save(path("roughness.png")).unwrap();
    grey_of(|_, y| (255 - y / 4) as u8).save(path("occlusion.png")).unwrap();
    MaterialFiles {
        base_color: path("base_color.png"),
        normal: path("normal.png"),
        surface: SurfaceFiles::Separate {
            roughness: path("roughness.png"),
            occlusion: path("occlusion.png"),
        },
    }
}

/// Four by four domes, which are blue on grey.
fn domes(folder: &Path) -> MaterialFiles {
    let dome = |x: u32, y: u32| {
        let from_middle = |at: u32| ((at % 64) as f32 - 31.5) / 28.0;
        let (right, up) = (from_middle(x), -from_middle(y));
        let flat = right * right + up * up;
        (flat < 1.0).then(|| [right * 0.7, up * 0.7, (1.0 - flat * 0.49).sqrt()])
    };
    let colour = picture_of(|x, y| dome(x, y).map_or([128; 3], |_| [20, 20, 250]));
    let normal = picture_of(|x, y| {
        dome(x, y).unwrap_or([0.0, 0.0, 1.0]).map(|n| ((n * 0.5 + 0.5) * 255.0).round() as u8)
    });
    separate(folder, &colour, &normal)
}

fn on(body: Body, shading: Shading, look: Option<Look>) -> View {
    View { level: body.level(), look, ..plain(shading) }
}

fn missing(folder: &Path) -> LoadError {
    let files = domes(folder);
    std::fs::remove_file(&files.normal).unwrap();
    Model::material(&files, 1.0).unwrap_err()
}

/// From one side of a dome to the other, the surface has to turn the way the eye goes: more to
/// the right further right, more upwards further up. In a dent it turns the other way, and so
/// it does in one direction if red or green are mixed up on some face.
#[test]
fn domes_are_raised_on_all_sides_of_every_body() {
    let folder = tempfile::tempdir().unwrap();
    let model = Model::material(&domes(folder.path()), 1.0).unwrap();
    for body in Body::ALL {
        for side in SIDES {
            if body == Body::Ground && !matches!(side, Side::Corner | Side::Top) {
                continue;
            }
            // Close enough for the domes to be more than a few pixels.
            let steps = if body == Body::Ground { 9.0 } else { 3.0 };
            let camera = Camera::default().looking_from(side).zoomed(steps);
            let shown = |shading| taken(&model, camera, on(body, shading, None));
            let (Some(colours), Some(normals)) = (shown(Shading::Colour), shown(Shading::Normals))
            else {
                return;
            };
            let (right, mut up, _) = camera.axes();
            if body == Body::Ground {
                // At a flat angle, further up means further away and hardly ever higher.
                up.y = 0.0;
            }
            let normal = |x: u32, y: u32| {
                let [x, y, z, _] = normals.get_pixel(x, y).0.map(|value| f32::from(value) / 127.5);
                vec3(x - 1.0, y - 1.0, z - 1.0)
            };
            let inside = |x: u32, y: u32| {
                let [r, _, b, alpha] = colours.get_pixel(x, y).0;
                alpha == 255 && r < 40 && b > 230
            };
            let (mut raised, mut all) = (0, 0);
            const STEP: u32 = 3;
            for (x, y) in
                (STEP..SIZE.1 - STEP).flat_map(|y| (STEP..SIZE.0 - STEP).map(move |x| (x, y)))
            {
                let ends = [(x - STEP, y), (x + STEP, y), (x, y - STEP), (x, y + STEP)];
                if !ends.iter().all(|(x, y)| inside(*x, *y)) {
                    continue;
                }
                let [left_end, right_end, upper, lower] = ends.map(|(x, y)| normal(x, y));
                all += 1;
                raised += u32::from(
                    (right_end - left_end).dot(right) > 0.0 && (upper - lower).dot(up) > 0.0,
                );
            }
            assert!(all > 1000, "{body:?} from {side:?}: only {all} pixels");
            assert!(raised * 100 > all * 96, "{body:?} from {side:?}: {raised} of {all}");
        }
    }
}

/// The directions in which the texture runs to the right and up, with the true length of one
/// picture, from the corners of a triangle.
fn run(triangle: &[(Vec3, Vec3, [f32; 4], [f32; 2])]) -> Option<(Vec3, Vec3)> {
    let (one, other) = (triangle[1].0 - triangle[0].0, triangle[2].0 - triangle[0].0);
    let uv = |corner: usize, axis: usize| triangle[corner].3[axis] - triangle[0].3[axis];
    let area = uv(1, 0) * uv(2, 1) - uv(2, 0) * uv(1, 1);
    if one.cross(other).length() < 1e-7 {
        return None;
    }
    let right = (one * uv(2, 1) - other * uv(1, 1)) * (1.0 / area);
    let up = (one * uv(2, 0) - other * uv(1, 0)) * (1.0 / area);
    Some((right, up))
}

#[test]
fn the_texture_is_upright_and_in_its_true_size() {
    let folder = tempfile::tempdir().unwrap();
    let files = domes(folder.path());
    for size in [0.3, 1.0, 1.7, 3.0] {
        let model = Model::material(&files, size).unwrap();
        assert_eq!(model.levels().len(), Body::ALL.len());
        let levels = model.levels();
        let side = levels[Body::Block.level()].size;
        assert!(side.iter().all(|length| (0.7..1.35).contains(length)), "{size}: {side:?}");
        assert!(levels[Body::Ball.level()].size.iter().all(|length| (length - 1.0).abs() < 1e-3));
        assert_eq!(levels[Body::Ground.level()].size, [4.0, 0.0, 4.0]);

        for body in Body::ALL {
            let corners = corners(&model.0, body.level());
            for triangle in corners.chunks_exact(3) {
                let Some((right, up)) = run(triangle) else { continue };
                let (position, normal, [x, y, z, sign], _) = triangle[0];
                let facing = (triangle[1].0 - position).cross(triangle[2].0 - position);
                assert!(facing.dot(normal) > 0.0, "{body:?}: inside out at {position:?}");
                assert!(vec3(x, y, z).dot(right) > 0.0, "{body:?}: wrong tangent at {position:?}");
                assert!(normal.cross(vec3(x, y, z)).dot(up) * sign > 0.0, "{body:?} {position:?}");
                // Flat faces of the block and the ground; there everything is exact.
                let flat = triangle.iter().all(|corner| (corner.1 - normal).length() < 1e-5);
                if body == Body::Ball || !flat {
                    continue;
                }
                let above = if normal.y.abs() < 0.5 {
                    Vec3::UP
                } else {
                    vec3(0.0, 0.0, -normal.y.signum())
                };
                assert!((up - above * size).length() < 1e-2 * size, "{body:?} {position:?} {up:?}");
                let aside = above.cross(normal);
                assert!((right - aside * size).length() < 1e-2 * size, "{body:?} {right:?}");
            }
        }
    }
}

/// Where two triangles meet, both show the same place of the texture, or one that lies whole
/// repeats away.
#[test]
fn ball_and_block_have_no_seam_around_them() {
    let folder = tempfile::tempdir().unwrap();
    let model = Model::material(&domes(folder.path()), 0.45).unwrap();
    for body in [Body::Ball, Body::Block] {
        let mut corners = corners(&model.0, body.level());
        // Top and bottom of the block only go on from the front. The points where three of its
        // edges meet are drawn together.
        let flat = |normal: Vec3| normal.y.abs() > 0.999;
        corners.retain(|corner| body == Body::Ball || !flat(corner.1));
        let place = |position: Vec3| position.array().map(|value| (value * 1e4).round() as i32);
        corners.sort_by_key(|corner| place(corner.0));
        let mut met = 0;
        for pair in corners.windows(2).filter(|pair| (pair[0].0 - pair[1].0).length() < 1e-5) {
            for axis in 0..2 {
                let apart = pair[0].3[axis] - pair[1].3[axis];
                assert!((apart - apart.round()).abs() < 2e-3, "{body:?} at {:?}", pair[0].0);
            }
            met += 1;
        }
        assert!(met > 200, "{body:?}: {met}");
    }
}

#[test]
fn every_body_fills_the_view() {
    let folder = tempfile::tempdir().unwrap();
    let model = Model::material(&domes(folder.path()), 1.0).unwrap();
    for body in Body::ALL {
        let view = on(body, Shading::Colour, None);
        let Some(picture) = taken(&model, Camera::default(), view) else { return };
        let columns =
            (0..SIZE.0).filter(|x| (0..SIZE.1).any(|y| picture.get_pixel(*x, y).0[3] > 0));
        let share = columns.count() as f32 / SIZE.0 as f32;
        assert!((0.7..1.0).contains(&share), "{body:?} covers {share} of the width");
    }
}

/// Applies a look the way the finishing tool does, pixel by pixel, and packs the result.
fn finished(folder: &Path, files: &MaterialFiles, look: Look) -> MaterialFiles {
    let SurfaceFiles::Separate { roughness, occlusion } = &files.surface else { unreachable!() };
    let open = |path: &PathBuf| image::open(path).unwrap();
    let (colour, normal) = (open(&files.base_color).into_rgb8(), open(&files.normal).into_rgb8());
    let (roughness, occlusion) = (open(roughness).into_luma8(), open(occlusion).into_luma8());
    let share = |value: u8| f32::from(value) / 255.0;
    let byte = |value: f32| (value * 255.0).round() as u8;
    let packed = picture_of(|x, y| {
        let rough = look.roughness(share(roughness.get_pixel(x, y).0[0]));
        let metal = look.metal.of(colour.get_pixel(x, y).0.map(share));
        [occlusion.get_pixel(x, y).0[0], byte(rough), byte(metal)]
    });
    let normal = picture_of(|x, y| {
        let [right, up, out] = normal.get_pixel(x, y).0.map(|value| share(value) * 2.0 - 1.0);
        let tilted = vec3(right * look.relief, up * look.relief, out).direction().unwrap();
        tilted.array().map(|value| byte(value * 0.5 + 0.5))
    });
    let (normal_file, packed_file) = (folder.join("done_normal.png"), folder.join("orm.png"));
    normal.save(&normal_file).unwrap();
    packed.save(&packed_file).unwrap();
    MaterialFiles {
        base_color: files.base_color.clone(),
        normal: normal_file,
        surface: SurfaceFiles::Packed(packed_file),
    }
}

#[test]
fn the_preview_shows_what_the_finished_files_will() {
    let folder = tempfile::tempdir().unwrap();
    // Broad bands of colour, from grey to orange, and a relief of broad waves.
    let colour = picture_of(|x, _| [180, (180 - x / 32 * 14) as u8, (180 - x / 32 * 22) as u8]);
    let wave = |at: u32| 128.0 + 70.0 * (at as f32 / 256.0 * std::f32::consts::TAU).sin();
    let normal = picture_of(|x, y| [wave(x) as u8, wave(y) as u8, 220]);
    let files = separate(folder.path(), &colour, &normal);
    let raw = Model::material(&files, 1.0).unwrap();

    let looks = [
        Look::default(),
        Look { relief: 0.0, gloss: 0.5, metal: Metal::None },
        Look { relief: 2.0, gloss: -0.5, metal: Metal::All },
        Look { relief: 0.5, gloss: 1.0, metal: Metal::GreyParts },
        Look { relief: 1.0, gloss: -1.0, metal: Metal::GreyParts },
    ];
    let mut lit: Vec<RgbaImage> = Vec::new();
    for look in looks {
        let done = Model::material(&finished(folder.path(), &files, look), 1.0).unwrap();
        for shading in [Shading::Roughness, Shading::Metallic, Shading::Normals, Shading::Lit] {
            let preview = taken(&raw, Camera::default(), on(Body::Ball, shading, Some(look)));
            let Some(preview) = preview else { return };
            let stored = taken(&done, Camera::default(), on(Body::Ball, shading, None)).unwrap();
            let apart = difference(&preview, &stored);
            assert!(apart < 0.8, "{look:?} in {shading:?}: {apart}");
            if shading == Shading::Lit {
                lit.push(preview);
            }
        }
    }
    for (index, one) in lit.iter().enumerate() {
        for other in &lit[index + 1..] {
            assert!(difference(one, other) > 1.0, "two looks are the same");
        }
    }

    // Without a look the maps are shown as they are, and nothing is metal.
    let shown = |look, shading| taken(&raw, Camera::default(), on(Body::Ball, shading, look));
    assert_eq!(shown(None, Shading::Lit), shown(Some(Look::default()), Shading::Lit));
    let metal = shown(None, Shading::Metallic).unwrap();
    assert!(metal.pixels().all(|pixel| pixel.0[..3] == [0; 3]));
}

#[test]
fn a_missing_or_damaged_picture_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let LoadError::Read(problem) = missing(folder.path()) else { panic!("not a missing file") };
    assert_eq!(problem.kind(), ErrorKind::NotFound);
    assert!(problem.to_string().contains("normal.png"), "{problem}");

    let files = domes(folder.path());
    let whole = std::fs::read(&files.base_color).unwrap();
    for bytes in [&b""[..], b"not a picture", &whole[..whole.len() / 2]] {
        std::fs::write(&files.base_color, bytes).unwrap();
        let Err(LoadError::Invalid(reason)) = Model::material(&files, 1.0) else {
            panic!("a damaged picture was loaded");
        };
        assert!(reason.starts_with("the picture base_color.png is damaged"), "{reason}");
    }
}

/// Maps may differ in size: every one covers the whole repeat.
#[test]
fn maps_of_different_sizes_go_together() {
    let folder = tempfile::tempdir().unwrap();
    let files = domes(folder.path());
    filled(64, 32, [128, 128, 255]).save(&files.normal).unwrap();
    let model = Model::material(&files, 1.0).unwrap();
    assert_eq!(model.texture_size(), Some((PIXELS, PIXELS)));
}

/// What the tool for building pieces writes: many nodes that are moved to their places, some of
/// them with the same mesh, two materials, and collision shapes for every piece.
#[test]
fn a_set_of_building_pieces_is_shown_completely() {
    let mut glb = Glb::default();
    for colour in [[200, 40, 40], [40, 40, 200]] {
        let texture = glb.texture(&filled(8, 8, colour), ImageFormat::Png);
        glb.materials.push(format!(
            r#"{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":{texture}}}}}}}"#
        ));
    }
    let pieces = ["wall", "doorway", "window", "floor", "stairs", "ramp"];
    for (index, piece) in pieces.iter().enumerate() {
        let place = format!(r#""name":"{piece}","translation":[{},0,0],"#, index * 2);
        let material = usize::from(index >= 3);
        let shape = block([1.0, 1.0, 1.0]);
        glb.mesh(&format!("old_town_{piece}_LOD0"), &shape, Some(material), &place);
        for part in 0..2 {
            let half = block([0.5, 1.0, 1.0]).moved([part as f32 * 0.5 - 0.25, 0.0, 0.0]);
            glb.mesh(&format!("old_town_{piece}_COL_{part:02}"), &half, None, &place);
        }
    }
    // The wall once more, as in the sample building.
    glb.nodes.push(r#"{"name":"wall again","translation":[12,0,0],"mesh":0}"#.into());
    let model = glb.model();

    assert_eq!(model.levels().len(), 1);
    assert_eq!(model.levels()[0].triangles, 7 * 12);
    assert!((model.levels()[0].size[0] - 13.0).abs() < 1e-4, "{:?}", model.levels()[0].size);
    assert_eq!(model.collision_shapes(), 12);
    assert_eq!((model.0.materials.len(), model.0.textures.len()), (2, 2));

    let camera = Camera::default().looking_from(Side::Front);
    let Some(picture) = taken(&model, camera, plain(Shading::Colour)) else { return };
    let size = iced::Size::new(SIZE.0 as f32, SIZE.1 as f32);
    let hulls = View { collision: true, ..plain(Shading::Colour) };
    let with_hulls = taken(&model, camera, hulls).unwrap();
    for index in 0..7 {
        let at = camera.on_screen(&model, 0, [index as f32 * 2.0, 0.2, 0.5], size).unwrap();
        let (x, y) = (at.x as u32, at.y as u32);
        let [r, _, b, alpha] = picture.get_pixel(x, y).0;
        let red = !(3..6).contains(&index);
        assert!(alpha == 255 && (r > b) == red, "piece {index}: {r} {b} {alpha}");
        // The second wall is a copy without collision shapes of its own.
        let covered = with_hulls.get_pixel(x, y) != picture.get_pixel(x, y);
        assert_eq!(covered, index < 6, "piece {index}");
    }
}
