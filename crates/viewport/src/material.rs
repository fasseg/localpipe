//! A material to look at: its pictures on a ball, a block and a piece of ground, all of them made
//! here and in one model.

use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread;

use crate::geometry::{self, Triangle};
use crate::load::{Shape, Surface, bounds, damaged};
use crate::math::{Vec3, vec3};
use crate::model::{Data, Hulls, Maps, Material, Texture};
use crate::{Camera, LoadError, texture};

/// Metres.
const BALL_RADIUS: f32 = 0.5;
/// Steps around the ball, and from its front to where it turns away.
const BALL_STEPS: (u32, u32) = (128, 32);
/// Metres along one side of the block, if the texture allows it.
const BLOCK_SIDE: f32 = 1.0;
/// How round the edges of the block are, as a share of its side.
const BLOCK_EDGE: f32 = 0.025;
const EDGE_STEPS: u32 = 6;
/// Metres along one side of the ground.
const GROUND_SIDE: f32 = 4.0;
/// How far the grid lies below the ground of the material, or the two would flicker.
const BELOW_GROUND: f32 = 0.02;

/// The files of a material: straight from the maps job, or finished with one packed picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialFiles {
    pub base_color: PathBuf,
    /// Green points up.
    pub normal: PathBuf,
    pub surface: SurfaceFiles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceFiles {
    /// Two grey pictures.
    Separate { roughness: PathBuf, occlusion: PathBuf },
    /// Occlusion in red, roughness in green and metal in blue.
    Packed(PathBuf),
}

/// What a material is shown on. All of them are in one model, as its levels in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Body {
    #[default]
    Ball,
    Block,
    Ground,
}

impl Body {
    pub const ALL: [Self; 3] = [Self::Ball, Self::Block, Self::Ground];

    /// For [`View::level`](crate::View::level).
    pub fn level(self) -> usize {
        self as usize
    }
}

pub fn load(files: &MaterialFiles, size: f32) -> Result<Data, LoadError> {
    let mut wanted: Vec<(&Path, bool)> = vec![(&files.base_color, true), (&files.normal, false)];
    match &files.surface {
        SurfaceFiles::Separate { roughness, occlusion } => {
            wanted.extend([(roughness.as_path(), false), (occlusion.as_path(), false)]);
        }
        SurfaceFiles::Packed(packed) => wanted.push((packed, false)),
    }
    let textures = thread::scope(|scope| {
        let read = |(path, colour)| scope.spawn(move || texture::file(path, colour));
        let running: Vec<_> = wanted.into_iter().map(read).collect();
        let done = running.into_iter().map(|it| it.join().unwrap_or_else(|_| Err(damaged())));
        done.collect::<Result<Vec<Texture>, LoadError>>()
    })?;
    // A roughness of its own is grey and says nothing about metal.
    let (occlusion, metallic) = match files.surface {
        SurfaceFiles::Separate { .. } => (3, 0.0),
        SurfaceFiles::Packed(_) => (2, 1.0),
    };
    let maps =
        Maps { colour: Some(0), normal: Some(1), surface: Some(2), occlusion: Some(occlusion) };
    let material = Material { metallic, maps, ..Material::default() };

    let size = if size.is_finite() { size.clamp(0.01, 100.0) } else { 1.0 };
    let shapes = Body::ALL.map(|body| {
        let mut shape = Shape::default();
        shape.add(&body.surface(size), 0);
        shape
    });
    let mut stands =
        shapes.iter().map(|shape| bounds(shape, &[])).collect::<Result<Vec<_>, LoadError>>()?;
    stands[Body::Ground.level()].ground -= BELOW_GROUND;
    Ok(Data {
        id: Data::next_id(),
        levels: shapes.iter().map(Shape::level).collect(),
        stands,
        trees: Data::trees(shapes.len()),
        meshes: shapes.into_iter().map(|shape| shape.mesh).collect(),
        hulls: Hulls::default(),
        materials: vec![material],
        textures,
        skeleton: None,
        offscreen: OnceLock::new(),
    })
}

/// A body while it is put together. Texture coordinates are in metres here, to the right and
/// up from the middle of the lower edge of the picture.
#[derive(Default)]
struct Net {
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    places: Vec<[f32; 2]>,
    triangles: Vec<Triangle>,
}

impl Net {
    fn corner(&mut self, position: Vec3, normal: Vec3, place: [f32; 2]) -> u32 {
        self.positions.push(position);
        self.normals.push(normal);
        self.places.push(place);
        self.positions.len() as u32 - 1
    }

    /// Four corners, counter-clockwise as seen from outside.
    fn square(&mut self, [a, b, c, d]: [u32; 4]) {
        self.triangles.extend([[a, b, c], [a, c, d]]);
    }

    /// `size` is how many metres the picture covers.
    fn surface(self, size: f32) -> Surface {
        let Self { positions, normals, places, triangles } = self;
        let uvs: Vec<[f32; 2]> =
            places.into_iter().map(|[right, up]| [0.5 + right / size, 1.0 - up / size]).collect();
        let tangents = geometry::tangents(&positions, &normals, &uvs, &triangles);
        Surface { positions, normals, tangents, uvs, triangles }
    }
}

impl Body {
    fn surface(self, size: f32) -> Surface {
        match self {
            Self::Ball => ball(size),
            Self::Block => block(size),
            Self::Ground => ground(size),
        }
    }
}

/// The picture lies on the ball like a cloth that is pressed on from where the camera stands at
/// first, with its middle in front. Its true size is there; towards the rim of the ball it is
/// pushed together by up to a third. The far half carries the same piece of cloth seen from
/// behind, so the two halves meet without a seam, and nowhere is the texture drawn together in
/// a pole. The price is that the far half shows the picture mirrored.
fn ball(size: f32) -> Surface {
    let (right, up, forward) = Camera::default().axes();
    let middle = vec3(0.0, BALL_RADIUS, 0.0);
    let (around, steps) = BALL_STEPS;
    let mut net = Net::default();
    for far in [false, true] {
        let first = net.positions.len() as u32;
        for ring in 0..=steps {
            let step = ring as f32 / steps as f32 * FRAC_PI_2;
            let (away, from_middle) =
                if far { (FRAC_PI_2 + step, FRAC_PI_2 - step) } else { (step, step) };
            for segment in 0..around {
                let (sine, cosine) = (TAU * segment as f32 / around as f32).sin_cos();
                let sideways = right * cosine + up * sine;
                let normal = sideways * away.sin() - forward * away.cos();
                let reach = from_middle * BALL_RADIUS;
                let place = [cosine * reach, size / 2.0 + sine * reach];
                net.corner(middle + normal * BALL_RADIUS, normal, place);
            }
        }
        for ring in 0..steps {
            for segment in 0..around {
                let next = (segment + 1) % around;
                let at = |ring: u32, segment: u32| first + ring * around + segment;
                net.square([
                    at(ring, segment),
                    at(ring + 1, segment),
                    at(ring + 1, next),
                    at(ring, next),
                ]);
            }
        }
    }
    net.surface(size)
}

/// The picture runs around the four sides like a label, a whole number of times, and from the
/// front on over the top and the bottom. The block gets the size that this needs.
fn block(size: f32) -> Surface {
    // The way around a block with a side of 1: four flat parts and four quarters of a circle.
    let around = 4.0 * (1.0 - 2.0 * BLOCK_EDGE) + TAU * BLOCK_EDGE;
    let repeats = (around * BLOCK_SIDE / size).round().max(1.0);
    let side = repeats * size / around;
    let edge = side * BLOCK_EDGE;
    let flat = side - 2.0 * edge;
    let turn = |step: u32| step as f32 / EDGE_STEPS as f32 * FRAC_PI_2;

    // From the ground up: the height of the middle of the edge, the angle upwards, and the way.
    let mut rows = Vec::new();
    rows.extend((0..=EDGE_STEPS).map(|step| (edge, turn(step) - FRAC_PI_2, turn(step) * edge)));
    let upper = FRAC_PI_2 * edge + flat;
    rows.extend((0..=EDGE_STEPS).map(|step| (edge + flat, turn(step), upper + turn(step) * edge)));
    let top = upper + FRAC_PI_2 * edge;

    // From the left end of the front to the right: the middle of the edge, the angle around the
    // upright axis, and the way.
    let mut columns = Vec::new();
    let mut way = -flat / 2.0;
    for face in 0..4 {
        let angle = face as f32 * FRAC_PI_2;
        let (outward, right) = level_axes(angle);
        let (left_end, right_end) =
            ((outward - right) * (flat / 2.0), (outward + right) * (flat / 2.0));
        columns.push((left_end, angle, way));
        way += flat;
        columns.extend(
            (0..=EDGE_STEPS).map(|step| (right_end, angle + turn(step), way + turn(step) * edge)),
        );
        way += FRAC_PI_2 * edge;
    }
    columns.push((vec3(-flat / 2.0, 0.0, flat / 2.0), TAU, way));

    let mut net = Net::default();
    for (middle, angle, right) in &columns {
        let (outward, _) = level_axes(*angle);
        for (height, slope, up) in &rows {
            let normal = outward * slope.cos() + Vec3::UP * slope.sin();
            net.corner(*middle + Vec3::UP * *height + normal * edge, normal, [*right, *up]);
        }
    }
    let high = rows.len() as u32;
    for column in 0..columns.len() as u32 - 1 {
        for row in 0..high - 1 {
            let here = column * high + row;
            net.square([here, here + high, here + high + 1, here + 1]);
        }
    }

    let half = flat / 2.0;
    let mut plate = |height: f32, normal: Vec3, place: &dyn Fn(f32) -> f32| {
        // Seen from above the back is up in the picture, seen from below the front is.
        let near = half * normal.y;
        let corners = [(-half, near), (half, near), (half, -near), (-half, -near)];
        let corners =
            corners.map(|(x, z)| net.corner(vec3(x, height, z), normal, [x, place(half - z)]));
        net.square(corners);
    };
    plate(side, Vec3::UP, &|from_front| top + from_front);
    plate(0.0, -Vec3::UP, &|from_front| -from_front);
    net.surface(size)
}

/// Outward and to the right, for somebody who looks at an upright face that is turned by
/// `angle` from the front to the right.
fn level_axes(angle: f32) -> (Vec3, Vec3) {
    let (sine, cosine) = angle.sin_cos();
    (vec3(sine, 0.0, cosine), vec3(cosine, 0.0, -sine))
}

/// The upper edge of the picture points away from a viewer in front of it.
fn ground(size: f32) -> Surface {
    let half = GROUND_SIDE / 2.0;
    let mut net = Net::default();
    let corners = [(-half, half), (half, half), (half, -half), (-half, -half)];
    let corners = corners.map(|(x, z)| net.corner(vec3(x, 0.0, z), Vec3::UP, [x, size / 2.0 - z]));
    net.square(corners);
    net.surface(size)
}
