//! An invented person for the demo, as a picture and as a model that can get a skeleton.

use std::f32::consts::{PI, TAU};

use image::{Rgb, RgbImage};
use lp_core::rig::{Bone, Joint, Joints};

use super::object::{self, File, Mesh, Object, Part};
use crate::state::studio::prepare::Kind;

/// What a job is about: a person for characters, and a turned shape for everything else.
pub enum Thing {
    Object(Object),
    Figure(Figure),
}

impl Thing {
    pub fn new(kind: Option<Kind>, seed: u32) -> Self {
        match kind {
            Some(Kind::Character) => Self::Figure(Figure::new(seed)),
            _ => Self::Object(Object::new(seed)),
        }
    }

    /// See [`Object::picture`].
    pub fn picture(&self, width: u32, height: u32, noise: f32) -> RgbImage {
        match self {
            Self::Object(object) => object.picture(width, height, noise),
            Self::Figure(figure) => figure.picture(width, height, noise),
        }
    }

    /// See [`Object::glb`].
    pub fn glb(&self, height: f32, stands: bool, pale: bool, parts: &[Part]) -> Vec<u8> {
        match self {
            Self::Object(object) => object.glb(height, stands, pale, parts),
            Self::Figure(figure) => figure.glb(height, stands, pale, parts),
        }
    }

    /// With a skeleton, described in `lp_core::rig`. All `parts` are levels of detail.
    pub fn rigged(
        &self,
        height: f32,
        stands: bool,
        parts: &[Part],
        joints: &Joints,
        softness: f32,
    ) -> Vec<u8> {
        let mut file = File::default();
        let bottom = if stands { 0.0 } else { -height / 2.0 };
        let skeleton = Skeleton::new(joints, bottom);
        file.skeleton(&skeleton.heads);
        for part in parts {
            let mesh = match self {
                Self::Object(object) => object.mesh(part.segments, height, stands),
                Self::Figure(figure) => figure.mesh(part.segments, height, stands),
            };
            let weights = mesh.positions.iter().map(|place| skeleton.weights(*place, softness));
            file.add_bending(&part.name, &mesh, 0, &weights.collect::<Vec<_>>());
        }
        let images = match self {
            Self::Object(object) => object.images(false),
            Self::Figure(figure) => figure.images(false),
        };
        let images = images.map(|image| file.image(&image));
        file.finish(&images)
    }
}

const COLOURS: [[u8; 3]; 7] = [
    [120, 76, 60],
    [92, 122, 104],
    [156, 84, 70],
    [84, 98, 134],
    [176, 134, 62],
    [70, 74, 84],
    [128, 108, 140],
];
const SKINS: [[u8; 3]; 4] = [[224, 180, 150], [188, 138, 104], [140, 96, 70], [92, 62, 48]];

/// Which colour a limb has.
#[derive(Clone, Copy)]
enum Cloth {
    Skin,
    Shirt,
    Trousers,
    Shoes,
}

/// A round shape between two points of a person that is 1 high and stretches out the arms.
struct Limb {
    from: [f32; 3],
    to: [f32; 3],
    /// Radius at both ends.
    thick: (f32, f32),
    /// How much wider than deep it is.
    wide: f32,
    cloth: Cloth,
}

/// Those with an x other than 0 are on both sides.
const LIMBS: [Limb; 9] = [
    limb([0.0, 0.53, 0.0], [0.0, 0.76, 0.0], (0.075, 0.078), 1.4, Cloth::Shirt),
    limb([0.0, 0.8, 0.0], [0.0, 0.88, 0.0], (0.034, 0.032), 1.0, Cloth::Skin),
    limb([0.0, 0.91, 0.005], [0.0, 0.937, 0.005], (0.056, 0.063), 0.95, Cloth::Skin),
    limb([0.1, 0.8, 0.0], [0.27, 0.8, 0.0], (0.04, 0.032), 1.0, Cloth::Shirt),
    limb([0.27, 0.8, 0.0], [0.42, 0.8, 0.0], (0.032, 0.023), 1.0, Cloth::Shirt),
    limb([0.42, 0.8, 0.0], [0.475, 0.8, 0.0], (0.022, 0.025), 1.0, Cloth::Skin),
    limb([0.058, 0.52, 0.0], [0.062, 0.28, 0.004], (0.06, 0.044), 1.0, Cloth::Trousers),
    limb([0.062, 0.28, 0.004], [0.065, 0.05, -0.005], (0.044, 0.03), 1.0, Cloth::Trousers),
    limb([0.065, 0.027, -0.01], [0.07, 0.024, 0.08], (0.027, 0.024), 1.2, Cloth::Shoes),
];

const fn limb(from: [f32; 3], to: [f32; 3], thick: (f32, f32), wide: f32, cloth: Cloth) -> Limb {
    Limb { from, to, thick, wide, cloth }
}

pub struct Figure {
    colours: [[u8; 3]; 4],
}

impl Figure {
    fn new(seed: u32) -> Self {
        let pick = |n: usize| (seed as usize).wrapping_mul(31).wrapping_add(n * 3) >> n;
        let cloth = |n: usize| COLOURS[(pick(0) + 2 * n) % COLOURS.len()];
        Self { colours: [SKINS[pick(1) % SKINS.len()], cloth(0), cloth(1), cloth(2)] }
    }

    /// Each limb, on every side that has it.
    fn limbs() -> impl Iterator<Item = (&'static Limb, f32)> {
        let sides = |limb: &'static Limb| {
            let both = limb.from[0] > 0.0;
            [1.0, -1.0].into_iter().take(if both { 2 } else { 1 }).map(move |side| (limb, side))
        };
        LIMBS.iter().flat_map(sides)
    }

    fn picture(&self, width: u32, height: u32, noise: f32) -> RgbImage {
        let tall = height as f32 * 0.8;
        RgbImage::from_fn(width.max(1), height.max(1), |x, y| {
            let up = (height as f32 * 0.9 - y as f32) / tall;
            let across = (x as f32 - width as f32 / 2.0) / tall;
            let seen = Self::limbs().filter_map(|(limb, side)| {
                let (from, to) = (limb.from, limb.to);
                let at = [across * side - from[0], up - from[1]];
                let along = [to[0] - from[0], to[1] - from[1]];
                let length = (along[0] * along[0] + along[1] * along[1]).max(1e-9);
                let share = ((at[0] * along[0] + at[1] * along[1]) / length).clamp(0.0, 1.0);
                let radius = limb.thick.0 + (limb.thick.1 - limb.thick.0) * share;
                let off = [(at[0] - along[0] * share) / limb.wide, at[1] - along[1] * share];
                let off = off.map(|off| off / radius);
                let front = 1.0 - off[0] * off[0] - off[1] * off[1];
                // Light from the upper left.
                let light = 0.5 + 0.5 * front.max(0.0).sqrt() - 0.2 * off[0] * side + 0.15 * off[1];
                let nearness = front.max(0.0).sqrt() * radius;
                (front > 0.0).then_some((nearness, limb.cloth, light))
            });
            let pixel = match seen.max_by(|a, b| a.0.total_cmp(&b.0)) {
                Some((_, cloth, light)) => {
                    self.colours[cloth as usize].map(|c| f32::from(c) * light)
                }
                None => object::BACKGROUND.map(f32::from),
            };
            object::unfinished(pixel, (x, y), noise)
        })
    }

    fn glb(&self, height: f32, stands: bool, pale: bool, parts: &[Part]) -> Vec<u8> {
        let mut file = File::default();
        for part in parts {
            file.add(&part.name, &self.mesh(part.segments, height, stands), 0);
        }
        let images = self.images(pale).map(|image| file.image(&image));
        file.finish(&images)
    }

    /// The colours next to each other, and how rough they are.
    fn images(&self, pale: bool) -> [RgbImage; 2] {
        let colour = RgbImage::from_fn(256, 64, |x, _| {
            Rgb(self.colours[x as usize / 64].map(|c| if pale { c / 2 + 90 } else { c }))
        });
        [colour, RgbImage::from_pixel(256, 64, Rgb([255, 180, 0]))]
    }

    /// Fewer segments make it simpler. As many triangles as an [`Object`] with these segments.
    fn mesh(&self, segments: u32, height: f32, stands: bool) -> Mesh {
        let count = Self::limbs().count() as f32;
        let segments = (segments as f32 / count.sqrt()).max(5.0) as u32;
        let bottom = if stands { 0.0 } else { -height / 2.0 };
        let mut mesh = Mesh::default();
        for (limb, side) in Self::limbs() {
            limb.add_to(&mut mesh, segments, side);
        }
        for [x, y, z] in &mut mesh.positions {
            (*x, *y, *z) = (*x * height, *y * height + bottom, *z * height);
        }
        mesh
    }
}

impl Limb {
    fn add_to(&self, mesh: &mut Mesh, segments: u32, side: f32) {
        let first = mesh.positions.len() as u32;
        let way = direction(subtract(self.to, self.from));
        // Two directions around the limb. The first one is sideways, except for the arms.
        let other = if way[0].abs() > 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
        let lift = way[0] * other[0] + way[1] * other[1] + way[2] * other[2];
        let right = direction(std::array::from_fn(|i| other[i] - way[i] * lift));
        let up = cross(way, right);
        let (caps, rings) = ((segments / 4).max(2), segments.max(4));
        for ring in 0..=rings {
            // The ends are half balls, and the rest lies evenly between them.
            let (share, slope) = if ring <= caps {
                (0.0, -PI / 2.0 * (1.0 - ring as f32 / caps as f32))
            } else if ring + caps >= rings {
                (1.0, PI / 2.0 * (1.0 - (rings - ring) as f32 / caps as f32))
            } else {
                ((ring - caps) as f32 / (rings - 2 * caps) as f32, 0.0)
            };
            let radius = self.thick.0 + (self.thick.1 - self.thick.0) * share;
            for step in 0..=segments {
                let turn = step as f32 / segments as f32;
                let (sin, cos) = (turn * TAU).sin_cos();
                let normal: [f32; 3] = std::array::from_fn(|i| {
                    (right[i] * cos + up[i] * sin) * slope.cos() + way[i] * slope.sin()
                });
                let place: [f32; 3] = std::array::from_fn(|i| {
                    let middle = self.from[i] + (self.to[i] - self.from[i]) * share;
                    middle + normal[i] * radius * if i == 0 { self.wide } else { 1.0 }
                });
                mesh.positions.push([place[0] * side, place[1], place[2]]);
                let normal = direction([normal[0] / self.wide, normal[1], normal[2]]);
                mesh.normals.push([normal[0] * side, normal[1], normal[2]]);
                let across = 0.1 + 0.8 * turn;
                mesh.places
                    .push([(self.cloth as u32 as f32 + across) / 4.0, ring as f32 / rings as f32]);
            }
        }
        for ring in 0..rings {
            for step in 0..segments {
                let a = first + ring * (segments + 1) + step;
                let b = a + segments + 1;
                // A mirrored limb would be inside out.
                let corners = [[a, a + 1, b], [a + 1, b + 1, b]];
                let corners =
                    corners.map(|[a, b, c]| if side > 0.0 { [a, b, c] } else { [a, c, b] });
                mesh.indices.extend(corners.into_iter().flatten());
            }
        }
    }
}

/// Where the bones begin and end.
struct Skeleton {
    heads: [[f32; 3]; 23],
    tails: [[f32; 3]; 23],
}

impl Skeleton {
    fn new(joints: &Joints, ground: f32) -> Self {
        let at = |joint| joints.get(joint);
        let between = |from: [f32; 3], to: [f32; 3], share: f32| -> [f32; 3] {
            std::array::from_fn(|i| from[i] + (to[i] - from[i]) * share)
        };
        let (hips, chest, neck) = (at(Joint::Hips), at(Joint::Chest), at(Joint::Neck));
        let collar = |shoulder| {
            let [x, y, z] = between(neck, at(shoulder), 0.15);
            [x, y - 0.1 * (neck[1] - chest[1]), z]
        };
        let heads = Bone::ALL.map(|bone| match bone {
            Bone::Root => [hips[0], ground, hips[2]],
            Bone::Hips => hips,
            Bone::Spine => between(hips, chest, 1.0 / 3.0),
            Bone::Chest => between(hips, chest, 2.0 / 3.0),
            Bone::UpperChest => chest,
            Bone::Neck => neck,
            Bone::Head => at(Joint::Head),
            Bone::LeftShoulder => collar(Joint::LeftShoulder),
            Bone::RightShoulder => collar(Joint::RightShoulder),
            // After the collar bone, both lists go down the arm and then the leg.
            limb if limb < Bone::RightShoulder => at(Joint::ALL[limb as usize - 4]),
            limb => at(Joint::ALL[limb as usize - 5]),
        });
        let tails = Bone::ALL.map(|bone| {
            let own = heads[bone as usize];
            let onwards = |share: f32| {
                let before = heads[bone.parent().unwrap_or(bone) as usize];
                between(before, own, 1.0 + share)
            };
            match bone {
                Bone::Root | Bone::Hips => heads[Bone::Spine as usize],
                Bone::Head => [own[0], own[1] + 0.7 * (own[1] - chest[1]), own[2]],
                Bone::LeftHand | Bone::RightHand => onwards(0.4),
                Bone::LeftToes | Bone::RightToes => onwards(0.3),
                other => heads[other as usize + 1],
            }
        });
        Self { heads, tails }
    }

    /// The four bones that move this point the most, and how much. The closer, the more.
    fn weights(&self, place: [f32; 3], softness: f32) -> [(u8, f32); 4] {
        let sharp = 10.0 - 6.0 * softness;
        let mut near: Vec<(u8, f32)> = (Bone::Hips as usize..Bone::ALL.len())
            .map(|bone| (bone as u8, distance(place, self.heads[bone], self.tails[bone])))
            .collect();
        near.sort_by(|a, b| a.1.total_cmp(&b.1));
        let closest = near[0].1.max(1e-4);
        let pull = |far: f32| (closest / far.max(1e-4)).powf(sharp);
        let all: f32 = near[..4].iter().map(|(_, far)| pull(*far)).sum();
        std::array::from_fn(|i| (near[i].0, pull(near[i].1) / all))
    }
}

/// From a point to the line between two others.
fn distance(place: [f32; 3], from: [f32; 3], to: [f32; 3]) -> f32 {
    let (at, along) = (subtract(place, from), subtract(to, from));
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let share = (dot(at, along) / dot(along, along).max(1e-9)).clamp(0.0, 1.0);
    let off = subtract(at, along.map(|part| part * share));
    dot(off, off).sqrt()
}

fn subtract(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn direction(a: [f32; 3]) -> [f32; 3] {
    let length = a.iter().map(|part| part * part).sum::<f32>().sqrt().max(1e-9);
    a.map(|part| part / length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_figure_stands_on_the_ground_and_has_weights_that_add_up() {
        let mesh = Figure::new(3).mesh(60, 1.8, true);
        let up = |pick: fn(f32, f32) -> f32, start| {
            mesh.positions.iter().map(|place| place[1]).fold(start, pick)
        };
        let (low, high) = (up(f32::min, f32::MAX), up(f32::max, f32::MIN));
        assert!(low.abs() < 0.01 && (high - 1.8).abs() < 0.01, "{low} to {high}");

        let joints = Joints::new(|joint| match joint {
            Joint::LeftShoulder => [0.2, 1.45, 0.0],
            Joint::LeftElbow => [0.5, 1.45, 0.0],
            Joint::LeftWrist => [0.75, 1.45, 0.0],
            other => [0.0, 0.1 * other as usize as f32, 0.0],
        });
        let skeleton = Skeleton::new(&joints, 0.0);
        assert_eq!(skeleton.heads[Bone::LeftUpperArm as usize], [0.2, 1.45, 0.0]);
        assert_eq!(skeleton.heads[Bone::LeftHand as usize], [0.75, 1.45, 0.0]);
        for (left, right) in
            [(Bone::LeftUpperLeg, Joint::LeftHip), (Bone::RightToes, Joint::RightToes)]
        {
            assert_eq!(skeleton.heads[left as usize], joints.get(right));
        }
        let weights = skeleton.weights([0.65, 1.48, 0.0], 0.5);
        assert_eq!(weights[0].0, Bone::LeftLowerArm as u8);
        assert!((weights.iter().map(|(_, weight)| weight).sum::<f32>() - 1.0).abs() < 1e-5);
    }
}
