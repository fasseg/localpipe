//! What a file may leave out and the viewer needs: surface directions for lighting and for the
//! normal texture, and the real edges of collision shapes.

use std::collections::HashMap;

use crate::math::{Vec3, vec3};

pub type Triangle = [u32; 3];

/// Smooth surface directions for a mesh that has none. Corners count by their angle, so that
/// the result does not depend on how a face is cut into triangles. Only triangles that share
/// a vertex are smoothed into each other, which keeps the edges that the file has split.
pub fn normals(positions: &[Vec3], triangles: &[Triangle]) -> Vec<Vec3> {
    let mut sums = vec![Vec3::ZERO; positions.len()];
    for triangle in triangles {
        let corners = triangle.map(|index| positions[index as usize]);
        let Some(facing) = (corners[1] - corners[0]).cross(corners[2] - corners[0]).direction()
        else {
            continue;
        };
        for corner in 0..3 {
            let index = triangle[corner] as usize;
            sums[index] = sums[index] + facing * angle(&corners, corner);
        }
    }
    sums.into_iter().map(|sum| sum.direction().unwrap_or(Vec3::UP)).collect()
}

/// Directions along the texture for a mesh that has none, as glTF stores them: the direction in
/// which the texture runs to the right, and 1 or -1 to say on which side its upper edge lies
/// (`cross(normal, tangent) * sign` points up in the picture).
pub fn tangents(
    positions: &[Vec3],
    normals: &[Vec3],
    uvs: &[[f32; 2]],
    triangles: &[Triangle],
) -> Vec<[f32; 4]> {
    let mut rights = vec![Vec3::ZERO; positions.len()];
    let mut ups = vec![Vec3::ZERO; positions.len()];
    for triangle in triangles {
        let corners = triangle.map(|index| positions[index as usize]);
        let [a, b, c] = triangle.map(|index| uvs[index as usize]);
        let (edge1, edge2) = (corners[1] - corners[0], corners[2] - corners[0]);
        let (u1, v1, u2, v2) = (b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]);
        let area = u1 * v2 - u2 * v1;
        if area.abs() < 1e-20 || !area.is_finite() {
            continue;
        }
        let right = (edge1 * v2 - edge2 * v1) * (1.0 / area);
        // Texture coordinates count downwards from the top of the picture.
        let up = (edge1 * u2 - edge2 * u1) * (1.0 / area);
        let (Some(right), Some(up)) = (right.direction(), up.direction()) else {
            continue;
        };
        for corner in 0..3 {
            let index = triangle[corner] as usize;
            let weight = angle(&corners, corner);
            rights[index] = rights[index] + right * weight;
            ups[index] = ups[index] + up * weight;
        }
    }
    (0..positions.len())
        .map(|index| {
            let normal = normals[index];
            let right = rights[index] - normal * normal.dot(rights[index]);
            let right = right.direction().unwrap_or_else(|| any_across(normal));
            let sign = if normal.cross(right).dot(ups[index]) < 0.0 { -1.0 } else { 1.0 };
            [right.x, right.y, right.z, sign]
        })
        .collect()
}

/// For every triangle of a collision shape, which of its three sides are edges of the shape
/// and not just cuts through a flat face. Side `n` lies opposite corner `n`.
pub fn edges(positions: &[Vec3], triangles: &[Triangle]) -> Vec<[bool; 3]> {
    // Files repeat a corner for every face that meets there, so corners count as the same by
    // their position.
    let mut places: HashMap<[u32; 3], u32> = HashMap::new();
    let ids: Vec<u32> = positions
        .iter()
        .map(|position| {
            let next = places.len() as u32;
            *places.entry(position.array().map(|value| (value + 0.0).to_bits())).or_insert(next)
        })
        .collect();
    let side = |triangle: &Triangle, opposite: usize| {
        let a = ids[triangle[(opposite + 1) % 3] as usize];
        let b = ids[triangle[(opposite + 2) % 3] as usize];
        (a.min(b), a.max(b))
    };
    let facing = |triangle: &Triangle| {
        let [a, b, c] = triangle.map(|index| positions[index as usize]);
        (b - a).cross(c - a).direction()
    };

    let mut neighbours: HashMap<(u32, u32), Vec<Vec3>> = HashMap::new();
    for triangle in triangles {
        if let Some(facing) = facing(triangle) {
            for opposite in 0..3 {
                neighbours.entry(side(triangle, opposite)).or_default().push(facing);
            }
        }
    }
    triangles
        .iter()
        .map(|triangle| {
            [0, 1, 2].map(|opposite| {
                let faces =
                    neighbours.get(&side(triangle, opposite)).map_or(&[][..], Vec::as_slice);
                // About two degrees between the faces.
                !matches!(faces, [one, other] if one.dot(*other) > 0.9994)
            })
        })
        .collect()
}

/// The angle of a triangle at one corner, in radians.
fn angle(corners: &[Vec3; 3], corner: usize) -> f32 {
    let here = corners[corner];
    let to_next = (corners[(corner + 1) % 3] - here).direction();
    let to_last = (corners[(corner + 2) % 3] - here).direction();
    match (to_next, to_last) {
        (Some(next), Some(last)) => next.dot(last).clamp(-1.0, 1.0).acos(),
        _ => 0.0,
    }
}

/// Some direction at a right angle to `normal`.
fn any_across(normal: Vec3) -> Vec3 {
    let other = if normal.x.abs() < 0.9 { vec3(1.0, 0.0, 0.0) } else { Vec3::UP };
    normal.cross(other).direction().unwrap_or(vec3(0.0, 0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square in the ground, seen from above, with the texture upright for a viewer who
    /// looks from +Z: u runs along +X and v from the far to the near side.
    fn square() -> (Vec<Vec3>, Vec<[f32; 2]>, Vec<Triangle>) {
        let positions = vec![
            vec3(0.0, 0.0, 0.0),
            vec3(1.0, 0.0, 0.0),
            vec3(1.0, 0.0, 1.0),
            vec3(0.0, 0.0, 1.0),
        ];
        let uvs = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        (positions, uvs, vec![[0, 2, 1], [0, 3, 2]])
    }

    #[test]
    fn missing_normals_point_out_of_the_faces() {
        let (positions, _, triangles) = square();
        for normal in normals(&positions, &triangles) {
            assert!((normal - Vec3::UP).length() < 1e-5, "{normal:?}");
        }
        // A corner of a cube that shares its vertices is smoothed evenly, however the faces
        // are cut.
        let positions = vec![Vec3::ZERO, vec3(1.0, 0.0, 0.0), Vec3::UP, vec3(0.0, 0.0, 1.0)];
        let corner = normals(&positions, &[[0, 2, 1], [0, 1, 3], [0, 3, 2]])[0];
        let even = vec3(-1.0, -1.0, -1.0).direction().unwrap();
        assert!((corner - even).length() < 1e-5, "{corner:?}");
        // Nothing breaks on triangles without an area or on unused vertices.
        let flat = normals(&[Vec3::ZERO, Vec3::ZERO, Vec3::UP], &[[0, 1, 1]]);
        assert!(flat.iter().all(|normal| *normal == Vec3::UP));
    }

    #[test]
    fn tangents_follow_the_texture() {
        let (positions, uvs, triangles) = square();
        let normals = normals(&positions, &triangles);
        for [x, y, z, sign] in tangents(&positions, &normals, &uvs, &triangles) {
            assert!((vec3(x, y, z) - vec3(1.0, 0.0, 0.0)).length() < 1e-5);
            // The upper edge of the picture is at -Z, and so is cross(normal, tangent).
            assert_eq!(sign, 1.0);
        }
        // A mirrored texture has its upper edge on the other side.
        let mirrored: Vec<[f32; 2]> = uvs.iter().map(|[u, v]| [*u, 1.0 - v]).collect();
        for tangent in tangents(&positions, &normals, &mirrored, &triangles) {
            assert_eq!(tangent, [1.0, 0.0, 0.0, -1.0]);
        }
        // Without usable texture coordinates there still is a direction across the normal.
        let same = vec![[0.5, 0.5]; 4];
        for [x, y, z, sign] in tangents(&positions, &normals, &same, &triangles) {
            let tangent = vec3(x, y, z);
            assert!((tangent.length() - 1.0).abs() < 1e-5 && tangent.dot(Vec3::UP).abs() < 1e-5);
            assert_eq!(sign, 1.0);
        }
    }

    #[test]
    fn a_box_shows_its_twelve_edges_and_no_diagonals() {
        // Every face has its own four corners, as exporters write them.
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        for axis in 0..3 {
            for side in [0.0, 1.0] {
                let first = positions.len() as u32;
                for (a, b) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                    let mut corner = [0.0; 3];
                    corner[axis] = side;
                    corner[(axis + 1) % 3] = a;
                    corner[(axis + 2) % 3] = b;
                    positions.push(Vec3::from(corner));
                }
                triangles.push([first, first + 1, first + 2]);
                triangles.push([first, first + 2, first + 3]);
            }
        }
        let edges = edges(&positions, &triangles);
        for face in edges.chunks(2) {
            // The cut through a face joins its first and third corner.
            assert_eq!(face, [[true, false, true], [true, true, false]]);
        }
        assert_eq!(edges.iter().flatten().filter(|edge| **edge).count(), 24);
    }

    #[test]
    fn open_borders_are_edges() {
        let (positions, _, triangles) = square();
        let edges = edges(&positions, &triangles);
        assert_eq!(edges, vec![[true, true, false], [true, false, true]]);
    }
}
