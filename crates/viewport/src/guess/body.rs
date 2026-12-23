//! Finds the parts of a body in its solid. All lengths are in cells.

use super::solid::{RIM, Solid};

/// A place in cells: across, up, to the front.
pub type Spot = [f32; 3];

pub struct Body<'a> {
    pub solid: &'a Solid,
    /// From the lowest to the highest cell.
    pub tall: f32,
    /// The plane that mirrors the left side to the right one.
    pub middle: f32,
    /// The greatest depth behind every cell of the picture from the front.
    front: Vec<f32>,
}

/// One leg, from the shape between the ground and the crotch.
pub struct Leg {
    /// The middle at every height, from the sole up to the crotch.
    pub line: Vec<Spot>,
    pub ankle: Spot,
    pub toes: Spot,
}

#[derive(Clone, Copy)]
pub struct Arm {
    pub shoulder: Spot,
    pub elbow: Spot,
    pub wrist: Spot,
}

impl Arm {
    pub fn mirrored(self, middle: f32) -> Self {
        let mirrored = |[x, y, z]: Spot| [2.0 * middle - x, y, z];
        Self {
            shoulder: mirrored(self.shoulder),
            elbow: mirrored(self.elbow),
            wrist: mirrored(self.wrist),
        }
    }
}

/// Contiguous cells of one column.
#[derive(Clone, Copy)]
struct Run {
    low: f32,
    high: f32,
}

impl<'a> Body<'a> {
    pub fn new(solid: &'a Solid) -> Self {
        let [x, y, _] = solid.size;
        let mut front = vec![0f32; x * y];
        for layer in solid.depths().chunks_exact(x * y) {
            for (front, deep) in front.iter_mut().zip(layer) {
                *front = front.max(*deep);
            }
        }
        let mut body = Self { solid, tall: (y - 2 * RIM) as f32, middle: 0.0, front };
        body.middle = body.mirror();
        body
    }

    fn at(&self, x: f32, y: f32) -> f32 {
        let [wide, high, _] = self.solid.size;
        let (x, y) = (x.round(), y.round());
        if x < 0.0 || y < 0.0 || x >= wide as f32 || y >= high as f32 {
            return 0.0;
        }
        self.front[x as usize + wide * y as usize]
    }

    /// Where a mirror covers most of the picture from the front with itself.
    fn mirror(&self) -> f32 {
        let [wide, high, _] = self.solid.size;
        let (mut sum, mut count) = (0.0, 0.0);
        for (index, deep) in self.front.iter().enumerate() {
            sum += f64::from(*deep) * (index % wide) as f64;
            count += f64::from(*deep);
        }
        let centre = (sum / count.max(1.0)) as f32;
        let reach = (self.tall * 0.12) as i32;
        let twice = (centre * 2.0).round() as i32;
        let covered = |twice: i32| {
            let mut covered = 0.0;
            for y in 0..high {
                let row = &self.front[y * wide..(y + 1) * wide];
                for (x, deep) in row.iter().enumerate().filter(|(_, deep)| **deep > 0.0) {
                    let other = twice - x as i32;
                    if other >= 0 && (other as usize) < wide {
                        covered += deep.min(row[other as usize]).sqrt();
                    }
                }
            }
            covered
        };
        let mut best = (twice, 0.0);
        for step in 0..=reach * 2 {
            // From the centre outwards, so that the nearest of equally good ones wins.
            let aside = (step + 1) / 2 * if step % 2 == 0 { 1 } else { -1 };
            let covered = covered(twice + aside);
            if covered > best.1 {
                best = (twice + aside, covered);
            }
        }
        best.0 as f32 / 2.0
    }

    /// The shallowest place near the middle and the deepest ones on both sides of it, at a height.
    /// What hangs in front of or behind the legs does not count.
    fn valley(&self, y: usize) -> (f32, f32) {
        let near = (self.tall * 0.04).round() as i32;
        let far = (self.tall * 0.2).round() as i32;
        let depth = self.solid.size[2];
        let deepest = |x: i32, from: usize, to: usize| {
            let x = self.middle.round() as i32 + x;
            let deep = |z| (self.solid.deep_at([x as f32, y as f32, z as f32]), z);
            (from..to).map(deep).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
        };
        let side = |s: i32| {
            let sides = (0..far).map(|x| deepest(s * x, 0, depth));
            sides.fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
        };
        let (left, right) = (side(1), side(-1));
        let thick = left.0.min(right.0);
        let reach = (thick * 1.2).max(2.0) as usize;
        let low = left.1.min(right.1).saturating_sub(reach);
        let high = (left.1.max(right.1) + reach + 1).min(depth);
        let least = (-near..=near).map(|x| deepest(x, low, high).0).fold(f32::MAX, f32::min);
        (least, thick)
    }

    /// The height at which the legs part. `None` if there are none.
    pub fn crotch(&self) -> Option<f32> {
        let rows = RIM..RIM + (self.tall * 0.8) as usize;
        let valleys: Vec<(f32, f32)> = rows.map(|y| self.valley(y)).collect();
        let joined = |&(least, thick): &(f32, f32)| thick > 0.0 && least >= 1f32.max(thick * 0.25);
        // Machines have holes above the legs too, so not every row has to be joined.
        let enough = (self.tall * 0.1) as usize;
        let start = valleys.windows(enough.max(1)).position(|rows| {
            joined(&rows[0]) && rows.iter().filter(|row| joined(row)).count() * 5 >= enough * 3
        })?;
        let height = start as f32 - valleys[start].0;
        let usual = self.tall * 0.12..self.tall * 0.62;
        usual.contains(&height).then_some(height + RIM as f32)
    }

    /// The middle of the part of a slice around `from`: the slice at a height for `up`, or
    /// from the side otherwise. Deep cells count most. `None` where nothing is.
    fn centre(&self, from: Spot, reach: f32, up: bool, keep: impl Fn(f32) -> bool) -> Option<Spot> {
        let (fixed, a) = if up { (1, 0) } else { (0, 1) };
        let size = self.solid.size;
        let mut spot = from;
        for _ in 0..3 {
            let mut sum = [0.0; 3];
            let range = |axis: usize| {
                let low = (spot[axis] - reach).max(0.0) as usize;
                low..((spot[axis] + reach) as usize + 2).min(size[axis])
            };
            let layer = spot[fixed].round().clamp(0.0, (size[fixed] - 1) as f32) as usize;
            for i in range(a).filter(|i| keep(*i as f32)) {
                for z in range(2) {
                    let mut cell = [layer; 3];
                    (cell[a], cell[2]) = (i, z);
                    let far = (i as f32 - spot[a]).hypot(z as f32 - spot[2]);
                    let weight = self.solid.deep(cell).powi(2);
                    if far <= reach && weight > 0.0 {
                        sum[0] += weight * i as f32;
                        sum[1] += weight * z as f32;
                        sum[2] += weight;
                    }
                }
            }
            if sum[2] == 0.0 {
                return None;
            }
            (spot[a], spot[2]) = (sum[0] / sum[2], sum[1] / sum[2]);
        }
        Some(spot)
    }

    /// The middle of the trunk at a height. The rows around it, given by how far they reach down
    /// and up, have a say in how far in front it is.
    pub fn trunk(&self, y: f32, down: f32, up: f32) -> Spot {
        let rows = (y - down).round() as i32..=(y + up).round() as i32;
        let front =
            middle_of(rows.filter_map(|row| self.trunk_row(row as f32)).map(|spot| spot[2]));
        [self.middle, y, front.unwrap_or(self.solid.size[2] as f32 / 2.0)]
    }

    fn trunk_row(&self, y: f32) -> Option<Spot> {
        let [_, _, z] = self.solid.size;
        let x = self.middle.round().max(0.0) as usize;
        let deepest = (0..z)
            .map(|z| (z, self.solid.deep_at([x as f32, y, z as f32])))
            .fold((0, 0.0), |best, next| if next.1 > best.1 { next } else { best });
        let from = [self.middle, y, deepest.0 as f32];
        let reach = (deepest.1 * 1.6).max(3.0);
        self.centre(from, reach, true, |_| true).filter(|_| deepest.1 > 0.0)
    }

    /// `side` is 1 for the left and -1 for the right side.
    pub fn leg(&self, side: f32, crotch: f32) -> Option<Leg> {
        let [_, _, z] = self.solid.size;
        let keep = |x: f32| (x - self.middle) * side > 0.0;
        let start = (crotch * 0.85).round().max(1.0);
        let mut deepest = ([0.0; 3], 0.0);
        for x in 0..(self.tall * 0.2) as i32 {
            let x = self.middle + side * (x as f32 + 0.5);
            for z in 0..z {
                let spot = [x.max(0.0), start, z as f32];
                let deep = self.solid.deep_at(spot);
                if deep > deepest.1 {
                    deepest = (spot, deep);
                }
            }
        }
        if deepest.1 == 0.0 {
            return None;
        }
        let reach = (deepest.1 * 1.8).max(self.tall * 0.04);
        let mut line = Vec::new();
        for (from, to) in [(start as i32, 0), (start as i32 + 1, crotch as i32 + 1)] {
            let mut spot = deepest.0;
            let step = if to < from { -1 } else { 1 };
            let mut y = from;
            while y != to {
                spot[1] = y as f32;
                if let Some(centre) = self.centre(spot, reach, true, keep) {
                    spot = centre;
                    line.push(spot);
                }
                y += step;
            }
        }
        line.sort_by(|a, b| a[1].total_cmp(&b[1]));
        if (line.len() as f32) < crotch * 0.6 {
            return None;
        }
        let (ankle, toes) = self.foot(&line, crotch, keep)?;
        Some(Leg { line, ankle, toes })
    }

    /// Ankle and ball of the foot.
    fn foot(&self, line: &[Spot], crotch: f32, keep: impl Fn(f32) -> bool) -> Option<(Spot, Spot)> {
        let shin = along(line, crotch * 0.25);
        let high = (crotch * 0.1).max(3.0);
        let [_, _, depth] = self.solid.size;
        let near = self.tall * 0.22;
        let mut sole = Vec::new();
        for y in RIM..=RIM + high as usize {
            for z in 0..depth {
                for x in (0..self.solid.size[0]).filter(|x| keep(*x as f32)) {
                    let spot = [x as f32, y as f32, z as f32];
                    let far = (spot[0] - shin[0]).hypot(spot[2] - shin[2]);
                    if self.solid.deep([x, y, z]) > 0.0 && far < near {
                        sole.push(spot);
                    }
                }
            }
        }
        // The toes are what is furthest in front of the shin.
        let ahead = |s: &Spot| (s[2] - shin[2]) + 0.3 * (s[0] - shin[0]).abs();
        let most = sole.iter().map(ahead).fold(0.0, f32::max);
        let front: Vec<&Spot> = sole.iter().filter(|s| ahead(s) >= most * 0.8).collect();
        let count = front.len().max(1) as f32;
        let dx = front.iter().map(|s| s[0] - shin[0]).sum::<f32>() / count;
        let dz = front.iter().map(|s| s[2] - shin[2]).sum::<f32>() / count;
        let long = dx.hypot(dz).max(1.0);
        let (dx, dz) = (dx / long, dz / long);
        let on = |s: &Spot| (s[0] - shin[0]) * dx + (s[2] - shin[2]) * dz;
        let heel = sole.iter().map(on).fold(0.0, f32::min);
        let length = sole.iter().map(on).fold(1.0, f32::max) - heel;
        let height = (length * 0.3).clamp(self.tall * 0.03, (crotch * 0.25).max(self.tall * 0.03));
        // The slice at the ankle already holds part of the foot, so the line of the shin counts.
        let [near, above] = [1.7, 2.7].map(|times| along(line, height * times));
        let mut ankle = between(near, above, -0.5);
        ankle[1] = height;
        let ball = heel + length * 0.7;
        let (mut top, mut across, mut count) = (0.0f32, 0.0, 0.0);
        for s in sole.iter().filter(|s| (on(s) - ball).abs() < 1.0) {
            top = top.max(s[1]);
            across += (s[0] - shin[0]) * dz - (s[2] - shin[2]) * dx;
            count += 1.0;
        }
        let across = across / f32::max(count, 1.0);
        let toes = [
            shin[0] + dx * ball + dz * across,
            RIM as f32 + ((top - RIM as f32) * 0.45).max(0.5),
            shin[2] + dz * ball - dx * across,
        ];
        Some((ankle, toes))
    }

    /// The cells above and below a place in the same column. The nearest ones if there is a gap.
    fn column(&self, [x, y, z]: Spot) -> Option<Run> {
        let solid = |y: f32| (-2..=2).any(|by| self.solid.deep_at([x, y, z + by as f32]) >= 1.0);
        let start = (0..(self.tall * 0.05) as i32)
            .flat_map(|step| [y + step as f32, y - step as f32])
            .find(|y| solid(*y))?;
        let (mut low, mut high) = (start, start);
        while solid(low - 1.0) {
            low -= 1.0;
        }
        while solid(high + 1.0) {
            high += 1.0;
        }
        Some(Run { low, high })
    }

    /// How far out and how high the tip of the hand is.
    fn tip(&self, side: f32) -> Option<Spot> {
        let [wide, _, depth] = self.solid.size;
        for out in (0..wide).rev() {
            let x = self.middle + side * out as f32;
            // Feet and hems may reach out further, but not up here.
            let (mut deepest, mut tip) = (0.0, None);
            for y in (self.tall * 0.25) as usize..=self.tall as usize {
                for z in 0..depth {
                    let spot = [x, y as f32, z as f32];
                    let deep = self.solid.deep_at(spot);
                    if deep > deepest {
                        (deepest, tip) = (deep, Some(spot));
                    }
                }
            }
            if tip.is_some() {
                return tip;
            }
        }
        None
    }

    /// `None` if nothing sticks out on this side like an arm.
    pub fn arm(&self, side: f32) -> Option<Arm> {
        let tall = self.tall;
        let out = |spot: &Spot| (spot[0] - self.middle) * side;
        let tip = self.tip(side).filter(|tip| out(tip) > tall * 0.22)?;
        // Follows the arm from the tip to the middle of the body.
        let mut spot = tip;
        let mut slope = 0.0;
        let mut line: Vec<Spot> = Vec::new();
        for step in (0..=out(&tip) as i32).rev() {
            spot[0] = self.middle + side * step as f32;
            spot[1] += slope;
            if let Some(centre) = self.centre(spot, tall * 0.055, false, |_| true) {
                spot = centre;
            }
            line.push(spot);
            let back = line.len().saturating_sub(9);
            slope = (spot[1] - line[back][1]) / (line.len() - 1 - back).max(1) as f32;
        }
        let runs: Vec<Option<Run>> = line.iter().map(|spot| self.column(*spot)).collect();

        let count = line.len();
        let outer = || runs[count / 5..count * 3 / 5].iter().flatten();
        let high = middle_of(outer().map(|run| run.high - run.low))?;
        let low = middle_of(outer().map(|run| run.low))?;
        if high > tall * 0.45 || low < tall * 0.17 {
            return None;
        }

        // The way from the tip to every place of the line.
        let mut way = vec![0.0];
        for pair in line.windows(2) {
            way.push(way[way.len() - 1] + distance(pair[0], pair[1]));
        }
        // In an average person the shoulder is this far out for the length of the arm.
        let average = (0..count).find(|i| out(&line[*i]) <= way[*i] * 0.3)?;
        let average = out(&line[average]);
        let is_arm = |i: usize| runs[i].is_some_and(|run| run.low > line[i][1] - tall * 0.13);
        let armpit = (0..count)
            .rev()
            .filter(|i| out(&line[*i]) >= tall * 0.04)
            .find(|i| is_arm(*i))
            .map_or(average, |i| out(&line[i]));
        let aside = (average + armpit.clamp(average * 0.75, average * 1.4)) / 2.0;
        let at = |far: f32| {
            let index = (0..count).find(|i| way[*i] >= far).unwrap_or(count - 1);
            (line[index], runs[index])
        };
        let inner = (0..count).find(|i| out(&line[*i]) <= aside)?;
        let mut shoulder = line[inner];
        if let Some(run) = runs[inner] {
            // Cloth and muscles below the arm pull its middle down.
            let steep = (line[inner / 2][1] - shoulder[1]).abs() / (way[inner] / 2.0).max(1.0);
            shoulder[1] +=
                0.5 * (run.high - shoulder[1]).clamp(0.0, tall * 0.07) * (1.0 - steep).max(0.0);
        }
        let length = way[inner];
        let (wrist, _) = at(length * 0.255);
        let (mut elbow, run) = at(length * (0.255 + 0.745 * 0.48));
        let straight = between(shoulder, wrist, 0.52);
        // A wide sleeve hangs below the arm.
        let sleeve = run.is_none_or(|run| run.high - run.low > tall * 0.15);
        let trust = if sleeve { 0.0 } else { 0.5 };
        elbow[1] = straight[1] + (elbow[1] - straight[1]) * trust;
        elbow[2] = straight[2] + (elbow[2] - straight[2]) * trust;
        Some(Arm { shoulder, elbow, wrist })
    }

    /// How far the body reaches to a side at a height, without gaps.
    pub fn edge(&self, side: f32, y: f32) -> f32 {
        (0..self.solid.size[0])
            .take_while(|x| self.at(self.middle + side * *x as f32, y) > 0.0)
            .count() as f32
    }

    /// The narrowest height of the neck between two heights. `None` if it does not show, as with
    /// long hair or a beard.
    pub fn neck(&self, from: f32, to: f32) -> Option<f32> {
        let width = |y: f32| self.edge(1.0, y) + self.edge(-1.0, y);
        let rows = || (from as i32..to as i32).map(|y| y as f32);
        let narrow =
            rows().filter(|y| width(*y) > 0.0).min_by(|a, b| width(*a).total_cmp(&width(*b)))?;
        let head = (narrow as i32..(self.tall as i32)).map(|y| width(y as f32)).fold(0.0, f32::max);
        let below = width(from - self.tall * 0.02);
        (width(narrow) < head * 0.8 && width(narrow) < below * 0.8).then_some(narrow)
    }
}

/// The median.
fn middle_of(values: impl Iterator<Item = f32>) -> Option<f32> {
    let mut values: Vec<f32> = values.collect();
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied()
}

pub fn distance(a: Spot, b: Spot) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

pub fn between(a: Spot, b: Spot, part: f32) -> Spot {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * part)
}

/// The place of a leg at a height. Its nearest end outside of it.
pub fn along(line: &[Spot], height: f32) -> Spot {
    let near = |spot: &&Spot| (spot[1] - height).abs();
    *line.iter().min_by(|a, b| near(a).total_cmp(&near(b))).unwrap_or(&[0.0; 3])
}
