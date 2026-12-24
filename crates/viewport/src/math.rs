//! The little linear algebra the viewer needs. Matrices are stored by columns, as in glTF and
//! WGSL, and depth runs from 0 to 1 as wgpu expects.

use std::ops::{Add, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    pub const ZERO: Self = vec3(0.0, 0.0, 0.0);
    pub const UP: Self = vec3(0.0, 1.0, 0.0);

    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub fn cross(self, other: Self) -> Self {
        vec3(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    /// The same direction with length one. `None` for a vector without a direction.
    pub fn direction(self) -> Option<Self> {
        let length = self.length();
        (length > 1e-20 && length.is_finite()).then(|| self * (1.0 / length))
    }

    pub fn min(self, other: Self) -> Self {
        vec3(self.x.min(other.x), self.y.min(other.y), self.z.min(other.z))
    }

    pub fn max(self, other: Self) -> Self {
        vec3(self.x.max(other.x), self.y.max(other.y), self.z.max(other.z))
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    pub fn array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

impl From<[f32; 3]> for Vec3 {
    fn from([x, y, z]: [f32; 3]) -> Self {
        vec3(x, y, z)
    }
}

impl Add for Vec3 {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        vec3(self.x + other.x, self.y + other.y, self.z + other.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        vec3(self.x - other.x, self.y - other.y, self.z - other.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Self;

    fn mul(self, factor: f32) -> Self {
        vec3(self.x * factor, self.y * factor, self.z * factor)
    }
}

impl Neg for Vec3 {
    type Output = Self;

    fn neg(self) -> Self {
        vec3(-self.x, -self.y, -self.z)
    }
}

/// `self.0[column][row]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub const IDENTITY: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    /// Looks from `eye` along `forward`. `right`, `up` and `forward` must be at right angles
    /// and of length one.
    pub fn view(eye: Vec3, right: Vec3, up: Vec3, forward: Vec3) -> Self {
        let back = -forward;
        Self([
            [right.x, up.x, back.x, 0.0],
            [right.y, up.y, back.y, 0.0],
            [right.z, up.z, back.z, 0.0],
            [-right.dot(eye), -up.dot(eye), -back.dot(eye), 1.0],
        ])
    }

    /// `fov` is the full upright angle in radians.
    pub fn perspective(fov: f32, aspect: f32, near: f32, far: f32) -> Self {
        let focal = 1.0 / (fov / 2.0).tan();
        let depth = far / (near - far);
        Self([
            [focal / aspect, 0.0, 0.0, 0.0],
            [0.0, focal, 0.0, 0.0],
            [0.0, 0.0, depth, -1.0],
            [0.0, 0.0, near * depth, 0.0],
        ])
    }

    /// A box of `2 * half` by `2 * half` in front of the viewer, from `near` to `far`.
    pub fn orthographic(half: f32, near: f32, far: f32) -> Self {
        let depth = 1.0 / (near - far);
        Self([
            [1.0 / half, 0.0, 0.0, 0.0],
            [0.0, 1.0 / half, 0.0, 0.0],
            [0.0, 0.0, depth, 0.0],
            [0.0, 0.0, near * depth, 1.0],
        ])
    }

    /// Moves by `by` and changes nothing else.
    pub fn moved(by: Vec3) -> Self {
        let mut moved = Self::IDENTITY;
        moved.0[3] = [by.x, by.y, by.z, 1.0];
        moved
    }

    /// Turns around `axis`, which must be of length one, by an angle that is given by its sine
    /// and cosine. Seen against the axis, a positive angle turns against the clock.
    fn turned(axis: Vec3, sine: f32, cosine: f32) -> Self {
        let Vec3 { x, y, z } = axis;
        let rest = 1.0 - cosine;
        Self([
            [cosine + x * x * rest, y * x * rest + z * sine, z * x * rest - y * sine, 0.0],
            [x * y * rest - z * sine, cosine + y * y * rest, z * y * rest + x * sine, 0.0],
            [x * z * rest + y * sine, y * z * rest - x * sine, cosine + z * z * rest, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// Turns around `axis`, of length one, by `angle` in radians.
    pub fn turn(axis: Vec3, angle: f32) -> Self {
        let (sine, cosine) = angle.sin_cos();
        Self::turned(axis, sine, cosine)
    }

    /// The turn of a quaternion (x, y, z, w), which must be of length one.
    pub fn of_quaternion([x, y, z, w]: [f32; 4]) -> Self {
        Self([
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w), 0.0],
            [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w), 0.0],
            [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y), 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// Turns the shortest way from one direction to another. Both must be of length one.
    pub fn turn_between(from: Vec3, to: Vec3) -> Self {
        let across = from.cross(to);
        match across.direction() {
            Some(axis) => Self::turned(axis, across.length(), from.dot(to)),
            None if from.dot(to) > 0.0 => Self::IDENTITY,
            // Straight back: half a turn around anything that stands across.
            None => {
                let other = if from.x.abs() < 0.9 { vec3(1.0, 0.0, 0.0) } else { Vec3::UP };
                let axis = from.cross(other).direction().unwrap_or(Vec3::UP);
                Self::turned(axis, 0.0, -1.0)
            }
        }
    }

    /// The fourth column: where the origin ends up.
    pub fn origin(&self) -> Vec3 {
        vec3(self.0[3][0], self.0[3][1], self.0[3][2])
    }

    /// The sum of matrices, each counted by a weight.
    pub fn blend(parts: impl IntoIterator<Item = (Self, f32)>) -> Self {
        let mut sum = [[0.0; 4]; 4];
        for (part, weight) in parts {
            for (cell, value) in sum.iter_mut().flatten().zip(part.0.iter().flatten()) {
                *cell += value * weight;
            }
        }
        Self(sum)
    }

    /// Where a point ends up, including the division for perspective. `None` behind the viewer.
    pub fn project(&self, point: Vec3) -> Option<Vec3> {
        let m = &self.0;
        let along = |row: usize| {
            m[0][row] * point.x + m[1][row] * point.y + m[2][row] * point.z + m[3][row]
        };
        let w = along(3);
        (w > 1e-6).then(|| vec3(along(0) / w, along(1) / w, along(2) / w))
    }

    /// For matrices without perspective, such as the places of nodes.
    pub fn point(&self, point: Vec3) -> Vec3 {
        let m = &self.0;
        let along = |row: usize| {
            m[0][row] * point.x + m[1][row] * point.y + m[2][row] * point.z + m[3][row]
        };
        vec3(along(0), along(1), along(2))
    }

    /// Turns and scales a direction, but does not move it.
    pub fn vector(&self, vector: Vec3) -> Vec3 {
        let m = &self.0;
        let along = |row: usize| m[0][row] * vector.x + m[1][row] * vector.y + m[2][row] * vector.z;
        vec3(along(0), along(1), along(2))
    }

    /// What surface normals have to be multiplied with (through [`Mat4::vector`]) when points
    /// are multiplied with `self`: the transposed inverse of the upper left part. `None` if the
    /// matrix squashes space flat.
    pub fn for_normals(&self) -> Option<Self> {
        let m = &self.0;
        let [a, b, c] = [0, 1, 2].map(|column| vec3(m[column][0], m[column][1], m[column][2]));
        let (bc, ca, ab) = (b.cross(c), c.cross(a), a.cross(b));
        let determinant = a.dot(bc);
        if determinant.abs() < 1e-30 || !determinant.is_finite() {
            return None;
        }
        let column = |v: Vec3| [v.x / determinant, v.y / determinant, v.z / determinant, 0.0];
        Some(Self([column(bc), column(ca), column(ab), [0.0, 0.0, 0.0, 1.0]]))
    }

    /// Whether the matrix mirrors, which turns triangles inside out.
    pub fn mirrors(&self) -> bool {
        let m = &self.0;
        let [a, b, c] = [0, 1, 2].map(|column| vec3(m[column][0], m[column][1], m[column][2]));
        a.dot(b.cross(c)) < 0.0
    }

    pub fn is_finite(&self) -> bool {
        self.0.iter().flatten().all(|value| value.is_finite())
    }

    pub fn array(&self) -> [f32; 16] {
        let mut flat = [0.0; 16];
        for (index, value) in self.0.iter().flatten().enumerate() {
            flat[index] = *value;
        }
        flat
    }
}

impl Mul for Mat4 {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        let mut product = [[0.0; 4]; 4];
        for (column, cells) in product.iter_mut().enumerate() {
            for (row, cell) in cells.iter_mut().enumerate() {
                *cell = (0..4).map(|k| self.0[k][row] * other.0[column][k]).sum();
            }
        }
        Self(product)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn products_apply_the_right_matrix_first() {
        let mut moved = Mat4::IDENTITY;
        moved.0[3] = [1.0, 2.0, 3.0, 1.0];
        let mut doubled = Mat4::IDENTITY;
        (doubled.0[0][0], doubled.0[1][1], doubled.0[2][2]) = (2.0, 2.0, 2.0);
        assert!(close((moved * doubled).point(vec3(1.0, 1.0, 1.0)), vec3(3.0, 4.0, 5.0)));
        assert!(close((doubled * moved).point(vec3(1.0, 1.0, 1.0)), vec3(4.0, 6.0, 8.0)));
    }

    #[test]
    fn normals_stay_upright_on_a_squashed_shape() {
        let mut squashed = Mat4::IDENTITY;
        squashed.0[1][1] = 0.1;
        // A slope of 45 degrees becomes flatter, so its normal points more upwards.
        let normal = squashed.for_normals().unwrap().vector(vec3(1.0, 1.0, 0.0));
        let normal = normal.direction().unwrap();
        assert!(normal.y > 0.99, "{normal:?}");
        let mut flat = Mat4::IDENTITY;
        flat.0[1][1] = 0.0;
        assert!(flat.for_normals().is_none());
    }

    #[test]
    fn turns_follow_the_right_hand() {
        let quarter = std::f32::consts::FRAC_PI_2;
        // Around the upright axis, the front turns to the left side.
        let turned = Mat4::turn(Vec3::UP, quarter).vector(vec3(0.0, 0.0, 1.0));
        assert!(close(turned, vec3(1.0, 0.0, 0.0)), "{turned:?}");
        // Around the axis from right to left, what is up leans forward.
        let leaning = Mat4::turn(vec3(1.0, 0.0, 0.0), quarter).vector(Vec3::UP);
        assert!(close(leaning, vec3(0.0, 0.0, 1.0)), "{leaning:?}");
        let axis = vec3(1.0, 2.0, -0.5).direction().unwrap();
        assert!(close(Mat4::turn(axis, 1.3).vector(axis), axis));
    }

    #[test]
    fn the_shortest_turn_reaches_its_direction() {
        let from = vec3(1.0, 0.0, 0.0);
        let to = vec3(0.2, -1.0, 0.3).direction().unwrap();
        let turn = Mat4::turn_between(from, to);
        assert!(close(turn.vector(from), to));
        // What stands across both stays where it is: nothing twists.
        let across = from.cross(to).direction().unwrap();
        assert!(close(turn.vector(across), across));
        assert_eq!(Mat4::turn_between(to, to), Mat4::IDENTITY);
        for from in [from, Vec3::UP, to] {
            let back = Mat4::turn_between(from, -from);
            assert!(close(back.vector(from), -from), "{from:?}");
            assert!(!back.mirrors());
        }
    }

    #[test]
    fn mirrors_are_recognised() {
        let mut mirror = Mat4::IDENTITY;
        mirror.0[0][0] = -1.0;
        assert!(mirror.mirrors());
        assert!(!Mat4::IDENTITY.mirrors());
    }

    #[test]
    fn the_view_looks_forward_and_depth_grows_with_distance() {
        let eye = vec3(0.0, 0.0, 5.0);
        let view = Mat4::view(eye, vec3(1.0, 0.0, 0.0), Vec3::UP, vec3(0.0, 0.0, -1.0));
        let all = Mat4::perspective(1.0, 1.0, 1.0, 10.0) * view;
        let near = all.project(vec3(0.0, 0.0, 4.0)).unwrap();
        let far = all.project(vec3(0.0, 0.0, -5.0)).unwrap();
        assert!(near.z.abs() < 1e-5 && (far.z - 1.0).abs() < 1e-5, "{near:?} {far:?}");
        assert!(all.project(vec3(1.0, 1.0, 0.0)).is_some_and(|p| p.x > 0.0 && p.y > 0.0));
        assert!(all.project(vec3(0.0, 0.0, 6.0)).is_none());
    }
}
