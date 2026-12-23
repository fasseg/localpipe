//! Finds where a line of sight crosses the surface of a model, fast enough to ask with every
//! move of the mouse: the triangles are sorted into boxes within boxes, and a line only looks
//! into the boxes it passes through.

use crate::load::position;
use crate::math::Vec3;
use crate::model::MESH_VERTEX;

/// Triangles in a box that is not divided further.
const LEAF: usize = 4;

pub struct Tree {
    /// The first is the box around everything. The first half of a divided box follows it
    /// directly.
    boxes: Vec<Box>,
    /// Sorted so that the triangles of a box lie together.
    triangles: Vec<[Vec3; 3]>,
}

struct Box {
    low: Vec3,
    high: Vec3,
    /// Of a box with triangles: the first one. Of a divided box: its second half.
    first: u32,
    /// Triangles in it, or 0 for a divided box.
    count: u32,
}

/// A place where a line of sight meets the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crossing {
    /// From the origin of the line, in its direction.
    pub distance: f32,
    /// Whether the line goes into the model here: it meets the outside of a triangle.
    pub enters: bool,
}

impl Tree {
    /// From the corners of a mesh, [`MESH_VERTEX`] bytes each.
    pub fn new(vertices: &[u8]) -> Self {
        let corner = |bytes: &[u8]| position(bytes);
        let mut triangles: Vec<[Vec3; 3]> = vertices
            .chunks_exact(3 * MESH_VERTEX)
            .map(|bytes| [0, 1, 2].map(|index| corner(&bytes[index * MESH_VERTEX..])))
            .collect();
        let mut boxes = Vec::with_capacity(triangles.len() / 2 + 1);
        if !triangles.is_empty() {
            divide(&mut boxes, &mut triangles, 0);
        }
        Self { boxes, triangles }
    }

    /// Every crossing of the line from `origin` in `direction`, the nearest first.
    pub fn crossings(&self, origin: Vec3, direction: Vec3) -> Vec<Crossing> {
        let mut found = Vec::new();
        if self.boxes.is_empty() || !(origin.is_finite() && direction.is_finite()) {
            return found;
        }
        let inverse = [1.0 / direction.x, 1.0 / direction.y, 1.0 / direction.z];
        let mut waiting = vec![0];
        while let Some(index) = waiting.pop() {
            let part = &self.boxes[index];
            if !part.is_crossed(origin, inverse) {
                continue;
            }
            if part.count == 0 {
                waiting.extend([index + 1, part.first as usize]);
                continue;
            }
            let triangles = &self.triangles[part.first as usize..][..part.count as usize];
            found
                .extend(triangles.iter().filter_map(|triangle| cross(triangle, origin, direction)));
        }
        found.sort_by(|one, other| one.distance.total_cmp(&other.distance));
        found
    }
}

impl Box {
    /// Whether the line passes through, in front of its origin.
    fn is_crossed(&self, origin: Vec3, inverse: [f32; 3]) -> bool {
        let (origin, low, high) = (origin.array(), self.low.array(), self.high.array());
        let (mut near, mut far) = (0.0_f32, f32::INFINITY);
        for axis in 0..3 {
            let one = (low[axis] - origin[axis]) * inverse[axis];
            let other = (high[axis] - origin[axis]) * inverse[axis];
            // A line along a side of the box gives no number here; such a side says nothing.
            near = near.max(one.min(other));
            far = far.min(one.max(other));
        }
        near <= far
    }
}

/// Puts the box around `triangles` and all boxes in it at the end of `boxes`. `first` is the
/// place of these triangles among all.
fn divide(boxes: &mut Vec<Box>, triangles: &mut [[Vec3; 3]], first: usize) {
    let corners = || triangles.iter().flatten().copied();
    let low = corners().fold(Vec3::from([f32::INFINITY; 3]), Vec3::min);
    let high = corners().fold(Vec3::from([f32::NEG_INFINITY; 3]), Vec3::max);
    let index = boxes.len();
    boxes.push(Box { low, high, first: first as u32, count: triangles.len() as u32 });
    if triangles.len() <= LEAF {
        return;
    }
    // Halved across its longest side, by the middles of the triangles.
    let size = (high - low).array();
    let axis = (0..3).max_by(|a, b| size[*a].total_cmp(&size[*b])).unwrap_or(0);
    let middle = |triangle: &[Vec3; 3]| {
        triangle[0].array()[axis] + triangle[1].array()[axis] + triangle[2].array()[axis]
    };
    let half = triangles.len() / 2;
    triangles.select_nth_unstable_by(half, |one, other| middle(one).total_cmp(&middle(other)));
    let (near, far) = triangles.split_at_mut(half);
    divide(boxes, near, first);
    let second = boxes.len();
    divide(boxes, far, first + half);
    (boxes[index].first, boxes[index].count) = (second as u32, 0);
}

/// Where a line meets a triangle, if it does in front of its origin.
fn cross(triangle: &[Vec3; 3], origin: Vec3, direction: Vec3) -> Option<Crossing> {
    let (side, other) = (triangle[1] - triangle[0], triangle[2] - triangle[0]);
    let across = direction.cross(other);
    let facing = side.dot(across);
    // A triangle without an area, or one that is seen exactly from its side.
    if facing.abs() < 1e-12 {
        return None;
    }
    let from_corner = origin - triangle[0];
    let u = from_corner.dot(across) / facing;
    let around = from_corner.cross(side);
    let v = direction.dot(around) / facing;
    if u < 0.0 || v < 0.0 || u + v > 1.0 {
        return None;
    }
    let distance = other.dot(around) / facing;
    (distance > 0.0 && distance.is_finite()).then_some(Crossing { distance, enters: facing > 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::vec3;
    use crate::tests::{ball, block, model};

    fn tree(shape: &crate::tests::Shape) -> Tree {
        let mut glb = crate::tests::Glb::default();
        glb.mesh("shape", shape, None, "");
        Tree::new(&model(&glb.file()).0.meshes[0].vertices)
    }

    #[test]
    fn a_line_through_a_ball_enters_and_leaves_it() {
        let tree = tree(&ball(32));
        let crossings = tree.crossings(vec3(0.1, 0.05, 3.0), vec3(0.0, 0.0, -1.0));
        let [first, second] = crossings[..] else { panic!("{crossings:?}") };
        assert!(first.enters && !second.enters);
        // The ball has a radius of 0.5, made of flat pieces.
        let half = (0.25_f32 - 0.1 * 0.1 - 0.05 * 0.05).sqrt();
        assert!((first.distance - (3.0 - half)).abs() < 0.005, "{first:?}");
        assert!((second.distance - (3.0 + half)).abs() < 0.005, "{second:?}");

        assert!(tree.crossings(vec3(0.6, 0.0, 3.0), vec3(0.0, 0.0, -1.0)).is_empty());
        // Nothing lies behind the origin, and a line that starts inside only leaves.
        assert!(tree.crossings(vec3(0.0, 0.0, 3.0), vec3(0.0, 0.0, 1.0)).is_empty());
        let inside = tree.crossings(Vec3::ZERO, vec3(0.3, 0.9, 0.1).direction().unwrap());
        assert!(matches!(inside[..], [Crossing { enters: false, .. }]), "{inside:?}");
    }

    #[test]
    fn lines_along_the_axes_and_the_sides_of_boxes_find_everything() {
        let size = [0.4, 1.0, 0.2];
        let tree = tree(&block(size));
        for axis in 0..3 {
            let mut origin = [0.05, 0.03, 0.02];
            origin[axis] = 5.0;
            let mut direction = [0.0; 3];
            direction[axis] = -1.0;
            let crossings = tree.crossings(origin.into(), direction.into());
            let distances: Vec<f32> = crossings.iter().map(|crossing| crossing.distance).collect();
            let wanted = [5.0 - size[axis] / 2.0, 5.0 + size[axis] / 2.0];
            assert!(
                distances.len() == 2
                    && (distances[0] - wanted[0]).abs() < 1e-4
                    && (distances[1] - wanted[1]).abs() < 1e-4,
                "{axis}: {crossings:?}"
            );
        }
        assert!(tree.crossings(vec3(f32::NAN, 0.0, 0.0), Vec3::UP).is_empty());
        assert!(Tree::new(&[]).crossings(Vec3::ZERO, Vec3::UP).is_empty());
    }

    /// The tree finds exactly what a look at every triangle finds.
    #[test]
    fn the_tree_misses_nothing() {
        let tree = tree(&ball(24));
        assert_eq!(tree.triangles.len(), 24 * 24 * 4);
        let mut state = 7_u32;
        let mut random = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        let mut crossed = 0;
        for _ in 0..300 {
            let origin = vec3(random(), random(), random()) * 3.0;
            let towards = vec3(random(), random(), random()) * 1.2;
            let Some(direction) = (towards - origin).direction() else { continue };
            let found = tree.crossings(origin, direction);
            let mut wanted: Vec<Crossing> = tree
                .triangles
                .iter()
                .filter_map(|triangle| cross(triangle, origin, direction))
                .collect();
            wanted.sort_by(|one, other| one.distance.total_cmp(&other.distance));
            assert_eq!(found, wanted);
            crossed += usize::from(!found.is_empty());
        }
        assert!(crossed > 100, "{crossed}");
    }
}
