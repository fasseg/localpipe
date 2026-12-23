//! A character as a block of small cells that are either inside or outside of it.

use crate::math::{Vec3, vec3};

/// Cells from the lowest to the highest point.
const TALL: f32 = 150.0;
/// Most cells of the whole block. Reached by things that are much wider than high.
const MOST_CELLS: f32 = 3_000_000.0;
/// Most points that are taken from the surface.
const MOST_POINTS: f32 = 8_000_000.0;
/// Free cells around the shape, so that the outside is one piece.
pub const RIM: usize = 2;

pub type Cell = [usize; 3];

pub struct Solid {
    /// Cells across, up and to the front.
    pub size: Cell,
    pub cell: f32,
    low: Vec3,
    /// How far it is to the outside, in cells. 0 outside.
    deep: Vec<f32>,
}

impl Solid {
    /// `None` if the triangles have no volume.
    pub fn new(corners: &[Vec3]) -> Option<Self> {
        let used = || corners.iter().filter(|corner| corner.is_finite());
        let first = *used().next()?;
        let (low, high) = used().fold((first, first), |(l, h), c| (l.min(*c), h.max(*c)));
        let span = high - low;
        let longest = span.x.max(span.y).max(span.z);
        let shortest = span.x.min(span.y).min(span.z);
        if !longest.is_finite() || shortest <= longest * 1e-3 || shortest < 1e-12 {
            return None;
        }
        let mut cell = span.y / TALL;
        let count =
            |cell: f32| [span.x, span.y, span.z].iter().map(|s| s / cell + 3.0).product::<f32>();
        while count(cell) > MOST_CELLS {
            cell *= 1.1;
        }
        let across = |span: f32| (span / cell).ceil() as usize + 1 + 2 * RIM;
        let size = [across(span.x), across(span.y), across(span.z)];
        let low = low - vec3(cell, cell, cell) * (RIM as f32 + 0.5);
        let mut solid = Self { size, cell, low, deep: Vec::new() };
        let mut inside = solid.surface(corners);
        solid.fill(&mut inside);
        solid.measure(&inside);
        Some(solid)
    }

    /// The cells that the triangles run through.
    fn surface(&self, corners: &[Vec3]) -> Vec<bool> {
        let mut hit = vec![false; self.size.iter().product()];
        let sides =
            |c: &[Vec3]| ((c[1] - c[0]) * (1.0 / self.cell), (c[2] - c[0]) * (1.0 / self.cell));
        let triangles =
            || corners.chunks_exact(3).filter(|c| c.iter().all(|corner| corner.is_finite()));
        let steps = |c: &[Vec3], fine: f32| {
            let (u, v) = sides(c);
            let longest = u.length().max(v.length()).max((u - v).length());
            (longest * fine).ceil().max(1.0)
        };
        let points =
            |fine: f32| triangles().map(|c| (steps(c, fine) + 1.0).powi(2) / 2.0).sum::<f32>();
        let mut fine = 2.0;
        while fine > 1e-5 && points(fine) > MOST_POINTS {
            fine *= 0.6;
        }
        for c in triangles() {
            let steps = steps(c, fine);
            let (u, v) = ((c[1] - c[0]) * (1.0 / steps), (c[2] - c[0]) * (1.0 / steps));
            for i in 0..=steps as usize {
                for j in 0..=steps as usize - i {
                    let cell = self.cell_at(c[0] + u * i as f32 + v * j as f32);
                    hit[self.index(cell)] = true;
                }
            }
        }
        hit
    }

    /// Fills what the surface encloses, slice by slice. A hole in the surface lets the outside
    /// only into the slices that run through it, and narrow slits do not count as holes. Being
    /// enclosed at one height is enough: skirts and robes are open below.
    fn fill(&self, hit: &mut [bool]) {
        let mut votes = vec![0u8; hit.len()];
        let step = [1, self.size[0], self.size[0] * self.size[1]];
        let walls: Vec<Cell> =
            (0..hit.len()).filter(|index| hit[*index]).map(|index| self.cell(index)).collect();
        for (axis, weight) in [(0, 2), (1, 2), (2, 1)] {
            let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
            let mut layers = vec![Vec::new(); self.size[axis]];
            walls.iter().for_each(|cell| layers[cell[axis]].push([cell[a], cell[b]]));
            for (layer, walls) in layers.iter().enumerate().filter(|(_, walls)| !walls.is_empty()) {
                Slice::new(walls).enclosed(|i, j, fully| {
                    let weight = if fully { weight } else { 1 };
                    votes[layer * step[axis] + i * step[a] + j * step[b]] += weight;
                });
            }
        }
        for (hit, votes) in hit.iter_mut().zip(votes) {
            *hit |= votes >= 2;
        }
    }

    /// Fills in how deep every cell lies: once from the lower and once from the upper end.
    fn measure(&mut self, inside: &[bool]) {
        self.deep = inside.iter().map(|inside| if *inside { f32::MAX } else { 0.0 }).collect();
        let around: Vec<(isize, f32)> = self.around();
        let (before, after) = around.split_at(13);
        let cells: Vec<usize> = (0..inside.len()).filter(|index| inside[*index]).collect();
        let mut pass = |index: usize, side: &[(isize, f32)]| {
            let near =
                side.iter().map(|(step, far)| self.deep[index.wrapping_add_signed(*step)] + far);
            self.deep[index] = near.fold(self.deep[index], f32::min);
        };
        cells.iter().for_each(|index| pass(*index, before));
        cells.iter().rev().for_each(|index| pass(*index, after));
    }

    /// The way to all 26 neighbours in the list of cells and in cells, in rising order.
    /// Only for cells that are not on the rim, which all solid ones are.
    pub fn around(&self) -> Vec<(isize, f32)> {
        let [x, y] = [self.size[0] as isize, self.size[1] as isize];
        let mut around = Vec::with_capacity(26);
        for k in -1..=1isize {
            for j in -1..=1isize {
                for i in -1..=1isize {
                    let far = ((i * i + j * j + k * k) as f32).sqrt();
                    if far > 0.0 {
                        around.push((i + x * (j + y * k), far));
                    }
                }
            }
        }
        around
    }

    pub fn index(&self, [x, y, z]: Cell) -> usize {
        x + self.size[0] * (y + self.size[1] * z)
    }

    pub fn cell(&self, index: usize) -> Cell {
        let [x, y, _] = self.size;
        [index % x, index / x % y, index / x / y]
    }

    /// The nearest one for places outside of the block.
    pub fn cell_at(&self, place: Vec3) -> Cell {
        let at = (place - self.low) * (1.0 / self.cell);
        let inner = |at: f32, size: usize| (at as usize).clamp(RIM, size - 1 - RIM);
        [inner(at.x, self.size[0]), inner(at.y, self.size[1]), inner(at.z, self.size[2])]
    }

    /// The middle of a cell. Parts of cells are fine.
    pub fn place(&self, [x, y, z]: [f32; 3]) -> Vec3 {
        self.low + vec3(x + 0.5, y + 0.5, z + 0.5) * self.cell
    }

    pub fn deep(&self, cell: Cell) -> f32 {
        self.deep[self.index(cell)]
    }

    /// 0 outside of the block.
    pub fn deep_at(&self, spot: [f32; 3]) -> f32 {
        let spot = spot.map(f32::round);
        let inside = (0..3).all(|axis| spot[axis] >= 0.0 && spot[axis] < self.size[axis] as f32);
        if inside { self.deep(spot.map(|value| value as usize)) } else { 0.0 }
    }

    /// The nearest place inside, if there is one within `reach` cells.
    pub fn inside(&self, spot: [f32; 3], reach: f32) -> Option<[f32; 3]> {
        if self.deep_at(spot) > 0.0 {
            return Some(spot);
        }
        let range = |axis: usize| {
            let low = (spot[axis] - reach).max(0.0) as usize;
            let high = (spot[axis] + reach).max(0.0) as usize + 1;
            low..high.min(self.size[axis])
        };
        let mut nearest = (reach, None);
        for z in range(2) {
            for y in range(1) {
                for x in range(0).filter(|x| self.deep([*x, y, z]) > 0.0) {
                    let cell = [x as f32, y as f32, z as f32];
                    let far = (0..3).map(|i| (cell[i] - spot[i]).powi(2)).sum::<f32>().sqrt();
                    if far < nearest.0 {
                        nearest = (far, Some(cell));
                    }
                }
            }
        }
        nearest.1
    }

    pub fn depths(&self) -> &[f32] {
        &self.deep
    }
}

/// The part of a slice through the block that holds something, while its inside is filled.
struct Slice {
    /// Where it begins in the block.
    start: [usize; 2],
    wide: usize,
    high: usize,
    wall: Vec<bool>,
    /// The wall with everything next to it.
    thick: Vec<bool>,
    outside: Vec<bool>,
    waiting: Vec<usize>,
}

impl Slice {
    /// `walls` lie at least [`RIM`] cells inside of the block.
    fn new(walls: &[[usize; 2]]) -> Self {
        let first = walls.first().copied().unwrap_or([RIM; 2]);
        let (low, high) = walls.iter().fold((first, first), |(low, high), wall| {
            let [a, b] = *wall;
            ([low[0].min(a), low[1].min(b)], [high[0].max(a), high[1].max(b)])
        });
        let start = low.map(|low| low - RIM);
        let [wide, high] = [0, 1].map(|axis| high[axis] - start[axis] + RIM + 1);
        let empty = vec![false; wide * high];
        let [wall, thick, outside] = [(); 3].map(|()| empty.clone());
        let mut slice = Self { start, wide, high, wall, thick, outside, waiting: Vec::new() };
        for [a, b] in walls {
            let (i, j) = (a - start[0], b - start[1]);
            slice.wall[i + j * wide] = true;
            slice.around(i, j).for_each(|index| slice.thick[index] = true);
        }
        slice
    }

    /// A cell with its eight neighbours. Walls never lie on the rim.
    fn around(&self, i: usize, j: usize) -> impl Iterator<Item = usize> + use<> {
        let (wide, i, j) = (self.wide, i.clamp(1, self.wide - 2), j.clamp(1, self.high - 2));
        (0..9).map(move |n| i + n % 3 - 1 + (j + n / 3 - 1) * wide)
    }

    /// Calls `found` for every cell that is enclosed, or would be without slits in the wall.
    fn enclosed(&mut self, mut found: impl FnMut(usize, usize, bool)) {
        self.flood(false);
        let whole: Vec<bool> = self.outside.iter().map(|outside| !outside).collect();
        let mut inside = whole.clone();
        // Once more with the slits closed. The gap between two legs is no slit: only places
        // that have some room around them are filled.
        self.flood(true);
        for j in 1..self.high - 1 {
            for i in 1..self.wide - 1 {
                let index = i + j * self.wide;
                if !self.outside[index] && !self.thick[index] {
                    self.around(i, j).for_each(|index| inside[index] = true);
                }
            }
        }
        for index in (0..inside.len()).filter(|index| inside[*index]) {
            let [a, b] = self.start;
            found(a + index % self.wide, b + index / self.wide, whole[index]);
        }
    }

    fn flood(&mut self, thick: bool) {
        let wall = if thick { &self.thick } else { &self.wall };
        self.outside.fill(false);
        // With thick walls the rim may be cut into pieces, so all of it is outside.
        for index in 0..self.outside.len() {
            let (i, j) = (index % self.wide, index / self.wide);
            if i == 0 || j == 0 || i == self.wide - 1 || j == self.high - 1 {
                self.outside[index] = true;
                self.waiting.push(index);
            }
        }
        while let Some(index) = self.waiting.pop() {
            let (i, j) = (index % self.wide, index / self.wide);
            let mut visit = |next: usize| {
                if !self.outside[next] && !wall[next] {
                    self.outside[next] = true;
                    self.waiting.push(next);
                }
            };
            if i > 0 {
                visit(index - 1);
            }
            if i + 1 < self.wide {
                visit(index + 1);
            }
            if j > 0 {
                visit(index - self.wide);
            }
            if j + 1 < self.high {
                visit(index + self.wide);
            }
        }
    }
}
