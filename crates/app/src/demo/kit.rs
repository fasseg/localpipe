//! Building pieces for the demo, all of them put together from boxes.

use image::RgbImage;
use lp_core::material::Piece;

use super::object::{File, Mesh};
use crate::state::materials::kit::{Kit, Pivot, fitted};

/// From the lowest to the highest corner, in metres.
type Block = [[f32; 3]; 2];

/// The pictures of a material and how many metres it covers.
pub struct Cover {
    pub base_color: RgbImage,
    pub orm: RgbImage,
    pub size: f64,
}

struct Sizes {
    grid: f32,
    height: f32,
    thickness: f32,
}

impl Sizes {
    /// With the corner of the piece at zero.
    fn blocks(&self, piece: Piece) -> Vec<Block> {
        let (g, h, t) = (self.grid, self.height, self.thickness);
        let wall = |from: f32, to: f32, low: f32, high: f32| [[from, low, 0.0], [to, high, t]];
        let steps = |count: u32| {
            let step = move |index: u32| {
                let share = |index: u32| index as f32 / count as f32;
                [[g * share(index), 0.0, 0.0], [g * share(index + 1), h * share(index + 1), g]]
            };
            (0..count).map(step).collect()
        };
        match piece {
            Piece::Wall => vec![wall(0.0, g, 0.0, h)],
            Piece::HalfWall => vec![wall(0.0, g / 2.0, 0.0, h)],
            Piece::Doorway | Piece::Archway => vec![
                wall(0.0, g * 0.28, 0.0, h),
                wall(g * 0.72, g, 0.0, h),
                wall(g * 0.28, g * 0.72, h * 0.72, h),
            ],
            Piece::Window => vec![
                wall(0.0, g * 0.25, 0.0, h),
                wall(g * 0.75, g, 0.0, h),
                wall(g * 0.25, g * 0.75, 0.0, h * 0.32),
                wall(g * 0.25, g * 0.75, h * 0.75, h),
            ],
            Piece::Post => vec![[[-t * 0.1, 0.0, -t * 0.1], [t * 1.1, h, t * 1.1]]],
            Piece::Floor => vec![[[0.0, -t, 0.0], [g, 0.0, g]]],
            Piece::Stairs => steps(12),
            Piece::Ramp => steps(48),
        }
    }
}

/// A piece somewhere. A turned one runs along Z.
struct Placed {
    piece: Piece,
    at: [f32; 3],
    turned: bool,
}

/// A corner of a building, only with the pieces that were chosen.
fn building(sizes: &Sizes, chosen: &[Piece]) -> Vec<Placed> {
    use Piece::{Doorway, Floor, HalfWall, Post, Ramp, Stairs, Wall, Window};
    let (g, h) = (sizes.grid, sizes.height);
    let plan = [
        (Floor, 0.0, 0.0, 0.0, false),
        (Floor, 1.0, 0.0, 0.0, false),
        (Floor, 0.0, 0.0, 1.0, false),
        (Floor, 1.0, 0.0, 1.0, false),
        (Floor, 0.0, 1.0, 0.0, false),
        (Doorway, 0.0, 0.0, 0.0, false),
        (Window, 1.0, 0.0, 0.0, false),
        (Wall, 0.0, 0.0, 0.0, true),
        (HalfWall, 0.0, 0.0, 1.0, true),
        (Window, 0.0, 1.0, 0.0, false),
        (Wall, 0.0, 1.0, 0.0, true),
        (Post, 0.0, 0.0, 0.0, false),
        (Post, 0.0, 0.0, 2.0, false),
        (Post, 2.0, 0.0, 0.0, false),
        (Stairs, 1.0, 0.0, 1.0, false),
        (Ramp, 0.0, 0.0, 2.0, false),
    ];
    let placed = plan.into_iter().filter(|(piece, ..)| chosen.contains(piece));
    placed
        .map(|(piece, x, y, z, turned)| Placed { piece, at: [x * g, y * h, z * g], turned })
        .collect()
}

/// Every piece on its own, with room between them.
fn side_by_side(sizes: &Sizes, chosen: &[Piece]) -> Vec<Placed> {
    let columns = chosen.len().div_ceil(2);
    let place = |(index, piece): (usize, &Piece)| {
        let (x, z) = ((index % columns) as f32, (index / columns) as f32);
        let at = [x * sizes.grid * 1.4, 0.0, z * sizes.grid * 2.2];
        Placed { piece: *piece, at, turned: false }
    };
    chosen.iter().enumerate().map(place).collect()
}

/// The two models of the job: the building, and all pieces.
pub fn models(kit: &Kit, walls: &Cover, floors: Option<&Cover>) -> [Vec<u8>; 2] {
    let metres = |size: Option<f64>, usual| size.unwrap_or(usual) as f32;
    let sizes = Sizes {
        grid: metres(kit.grid(), 4.0),
        height: metres(kit.height(), 3.0),
        thickness: metres(kit.thickness(), 0.2),
    };
    let covers: Vec<&Cover> = std::iter::once(walls).chain(floors).collect();
    let write = |placed: Vec<Placed>, pivot: f32| {
        let mut file = File::default();
        for (index, Placed { piece, at, turned }) in placed.into_iter().enumerate() {
            let is_floor = matches!(piece, Piece::Floor | Piece::Stairs | Piece::Ramp);
            let material = if is_floor { covers.len() - 1 } else { 0 };
            let size = fitted(covers[material].size, f64::from(sizes.grid)) as f32;
            let name = format!("{}_{index}_{}", kit.file_name(), piece.id());
            let blocks: Vec<Block> = sizes
                .blocks(piece)
                .into_iter()
                .map(|corners| {
                    corners.map(|[x, y, z]| {
                        let (x, z) = if turned { (z, x) } else { (x - pivot, z) };
                        [x + at[0], y + at[1], z + at[2]]
                    })
                })
                .collect();
            let mut whole = Mesh::default();
            blocks.iter().for_each(|block| add(&mut whole, block, size));
            file.add(&format!("{name}_LOD0"), &whole, material);
            for (number, block) in blocks.iter().enumerate() {
                let mut shape = Mesh::default();
                add(&mut shape, block, size);
                file.add(&format!("{name}_COL_{number:02}"), &shape, material);
            }
        }
        let images: Vec<_> = covers
            .iter()
            .flat_map(|cover| [&cover.base_color, &cover.orm])
            .map(|image| file.image(image))
            .collect();
        file.finish(&images)
    };
    let pivot = if kit.pivot == Pivot::Center { sizes.grid / 2.0 } else { 0.0 };
    [write(building(&sizes, &kit.pieces), 0.0), write(side_by_side(&sizes, &kit.pieces), pivot)]
}

/// The six sides of a block, with the texture in its real size.
fn add(mesh: &mut Mesh, [low, high]: &Block, size: f32) {
    // For each side: the axis it looks along, those of its picture to the right and up, and signs.
    const SIDES: [(usize, f32, usize, f32, usize, f32); 6] = [
        (2, 1.0, 0, 1.0, 1, 1.0),
        (2, -1.0, 0, -1.0, 1, 1.0),
        (0, 1.0, 2, -1.0, 1, 1.0),
        (0, -1.0, 2, 1.0, 1, 1.0),
        (1, 1.0, 0, 1.0, 2, -1.0),
        (1, -1.0, 0, 1.0, 2, 1.0),
    ];
    for (axis, sign, right, right_sign, up, up_sign) in SIDES {
        let start = mesh.positions.len() as u32;
        let end = |axis: usize, positive: bool| if positive { high[axis] } else { low[axis] };
        for (r, u) in [(false, false), (true, false), (true, true), (false, true)] {
            let mut position = [0.0; 3];
            position[axis] = end(axis, sign > 0.0);
            position[right] = end(right, r == (right_sign > 0.0));
            position[up] = end(up, u == (up_sign > 0.0));
            let mut normal = [0.0; 3];
            normal[axis] = sign;
            mesh.positions.push(position);
            mesh.normals.push(normal);
            mesh.places.push([position[right] * right_sign / size, -position[up] * up_sign / size]);
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|corner| start + corner));
    }
}
