//! Reads a GLB into a [`Data`]. Files come from anywhere, so nothing in them is trusted: every
//! size has a limit and every index is checked.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;

use gltf::json::validation::{Error as Problem, Validate};
use gltf::mesh::{Mode, Semantic};
use gltf::{Document, Gltf, Node, Primitive};
use lp_core::rig::Bone;

use crate::accessor::{floats, indices};
use crate::camera::Subject;
use crate::geometry::{self, Triangle};
use crate::math::{Mat4, Vec3, vec3};
use crate::model::{
    Data, HULL_VERTEX, Hulls, MESH_VERTEX, Material, Mesh, Part, SKIN_VERTEX, Stand,
};
use crate::names::{Role, role};
use crate::skeleton::Skeleton;
use crate::skin::{self, Follow, Skin, Skins};
use crate::texture::Textures;
use crate::{Level, LoadError};

/// One gigabyte. Models of the app have some ten megabytes.
const MAX_FILE: u64 = 1 << 30;
/// For all levels and collision shapes together. Every triangle needs 144 bytes, and one
/// level has to fit into a single buffer of the graphics card (256 MB).
const MAX_TRIANGLES: usize = 1_500_000;
/// Extensions that a file may require although the parser does not know them.
const UNDERSTOOD: [&str; 1] = [crate::texture::WEBP];

pub fn invalid(reason: &str) -> LoadError {
    LoadError::Invalid(reason.into())
}

pub fn damaged() -> LoadError {
    invalid("it is damaged")
}

pub fn file(path: &Path) -> Result<Data, LoadError> {
    let mut bytes = Vec::new();
    File::open(path)?.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(invalid("it is larger than one gigabyte"));
    }
    parse(&bytes)
}

pub fn parse(bytes: &[u8]) -> Result<Data, LoadError> {
    // The parser and the picture decoders are not ours. Should one of them give up on a file
    // in the hard way, this still is only a file that cannot be used.
    std::panic::catch_unwind(|| read(bytes)).unwrap_or_else(|_| Err(damaged()))
}

fn read(bytes: &[u8]) -> Result<Data, LoadError> {
    let not_a_model = || invalid("it is damaged or not a GLB file");
    let Gltf { document, blob } =
        Gltf::from_slice_without_validation(bytes).map_err(|_| not_a_model())?;
    check(&document)?;
    let blob = blob.unwrap_or_default();

    let nodes = placed(&document)?;
    let skins = Skins::read(&document, &blob, &nodes)?;
    // What no bone holds in a character stands on the ground with it.
    let root = skins.skeleton.as_ref().map(|skeleton| skeleton.joint(Bone::Root) as u32);
    let mut budget = MAX_TRIANGLES;
    let mut materials = Materials::default();
    let mut levels: BTreeMap<u32, Shape> = BTreeMap::new();
    let mut plain = Shape::following(root);
    let mut hulls: Vec<(u32, Surface)> = Vec::new();
    for Placed { node, place, .. } in &nodes {
        let Some(mesh) = node.mesh() else { continue };
        let role = mesh.name().and_then(role).or_else(|| node.name().and_then(role));
        let skin = skins.of(node);
        for primitive in mesh.primitives() {
            let Some(mut surface) = surface(&primitive, &blob, &mut budget)? else { continue };
            let follows = match skin {
                Some(skin) => {
                    skin::follows(&primitive, &blob, surface.positions.len(), skin.holds.len())?
                }
                None => None,
            };
            match (&follows, skin) {
                (Some(follows), Some(skin)) => surface.hold(follows, skin, place)?,
                _ => surface.place(place)?,
            }
            let follows = follows.filter(|_| skin.is_some_and(|skin| skin.poses));
            let follows = follows.as_deref();
            match role {
                Some(Role::Collision(number)) => hulls.push((number, surface)),
                Some(Role::Level(number)) => {
                    let material = materials.index(&primitive, &document)?;
                    let level = levels.entry(number).or_insert_with(|| Shape::following(root));
                    level.add_following(&surface, material, follows);
                }
                None => {
                    let material = materials.index(&primitive, &document)?;
                    plain.add_following(&surface, material, follows);
                }
            }
        }
    }

    // Parts without a level belong to every level. Without any level they are the model.
    let mut shapes: Vec<Shape> = levels.into_values().collect();
    if shapes.is_empty() {
        shapes.push(plain);
    } else if plain.triangles > 0 {
        shapes.iter_mut().for_each(|shape| shape.append(&plain));
    }
    if shapes.iter().any(|shape| shape.triangles == 0) {
        return Err(invalid("it contains no triangles"));
    }

    let stand = bounds(&shapes[0], &hulls)?;
    hulls.sort_by_key(|(number, _)| *number);
    let mut skeleton = skins.skeleton;
    if let Some(skeleton) = &mut skeleton {
        shapes[0].reaches(skeleton);
    }
    let Materials { list: materials, textures, .. } = materials;
    Ok(Data {
        id: Data::next_id(),
        levels: shapes.iter().map(Shape::level).collect(),
        stands: vec![stand; shapes.len()],
        trees: Data::trees(shapes.len()),
        meshes: shapes.into_iter().map(|shape| shape.mesh).collect(),
        hulls: hull_triangles(&hulls),
        materials,
        textures: textures.decode(&document, &blob)?,
        skeleton,
        offscreen: OnceLock::new(),
    })
}

/// What the parser checks itself when asked to, with two differences: a file may require
/// an extension that is handled here, and one that is not gets a message with its name.
fn check(document: &Document) -> Result<(), LoadError> {
    let root = document.as_json();
    let known = gltf::json::extensions::ENABLED_EXTENSIONS;
    let unknown =
        |name: &&String| !known.contains(&name.as_str()) && !UNDERSTOOD.contains(&name.as_str());
    if let Some(name) = root.extensions_required.iter().find(unknown) {
        let name: String = name.chars().filter(|c| c.is_ascii_graphic()).take(60).collect();
        return Err(LoadError::Invalid(format!(
            "it needs something that is not supported ({name})"
        )));
    }
    let mut sound = true;
    root.validate(root, gltf::json::Path::new, &mut |_, problem| {
        sound &= matches!(problem, Problem::Unsupported);
    });
    if sound { Ok(()) } else { Err(invalid("it is damaged or not a GLB file")) }
}

/// A node of the scene.
pub struct Placed<'a> {
    pub node: Node<'a>,
    /// From the space of the node to the world.
    pub place: Mat4,
    /// The number of the node it hangs on.
    pub parent: Option<usize>,
}

/// Every node of the scene with its place in the world. A file may tie its nodes into a knot,
/// so each one is visited once and without recursion.
fn placed(document: &Document) -> Result<Vec<Placed<'_>>, LoadError> {
    let count = document.nodes().count();
    let mut waiting: Vec<(Node<'_>, Mat4, Option<usize>)> =
        match document.default_scene().or_else(|| document.scenes().next()) {
            Some(scene) => scene.nodes().map(|node| (node, Mat4::IDENTITY, None)).collect(),
            None => {
                let mut child = vec![false; count];
                let children = document.nodes().flat_map(|node| node.children());
                children.for_each(|node| child[node.index()] = true);
                let roots = document.nodes().filter(|node| !child[node.index()]);
                roots.map(|node| (node, Mat4::IDENTITY, None)).collect()
            }
        };
    let mut seen = vec![false; count];
    let mut placed = Vec::new();
    while let Some((node, from_parent, parent)) = waiting.pop() {
        if std::mem::replace(&mut seen[node.index()], true) {
            continue;
        }
        let place = from_parent * Mat4(node.transform().matrix());
        if !place.is_finite() {
            return Err(damaged());
        }
        waiting.extend(node.children().map(|child| (child, place, Some(node.index()))));
        placed.push(Placed { node, place, parent });
    }
    Ok(placed)
}

/// The triangles of one part of a mesh, with everything a corner needs.
pub struct Surface {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// Empty without texture coordinates.
    pub tangents: Vec<[f32; 4]>,
    pub uvs: Vec<[f32; 2]>,
    pub triangles: Vec<Triangle>,
}

/// `None` for points and lines. Takes the triangles off `budget`.
fn surface(
    primitive: &Primitive<'_>,
    blob: &[u8],
    budget: &mut usize,
) -> Result<Option<Surface>, LoadError> {
    let Some(positions) = primitive.get(&Semantic::Positions) else { return Ok(None) };
    let corners = match primitive.indices() {
        Some(accessor) => accessor.count(),
        None => positions.count(),
    };
    // Before anything is read: the numbers alone say how much work and memory this will
    // take. Vertices that no triangle uses count as well.
    let triangles = match primitive.mode() {
        Mode::Triangles => corners / 3,
        Mode::TriangleStrip | Mode::TriangleFan => corners.saturating_sub(2),
        _ => return Ok(None),
    };
    *budget = budget
        .checked_sub(triangles.max(positions.count() / 3))
        .ok_or_else(|| invalid("it has more than one and a half million triangles"))?;

    let positions: Vec<Vec3> = floats::<3>(&positions, blob)?.into_iter().map(Vec3::from).collect();
    if !positions.iter().all(|position| position.is_finite()) {
        return Err(damaged());
    }
    let corners = match primitive.indices() {
        Some(accessor) => indices(&accessor, blob)?,
        None => (0..positions.len() as u32).collect(),
    };
    if corners.iter().any(|corner| *corner as usize >= positions.len()) {
        return Err(damaged());
    }
    let triangles: Vec<Triangle> = match primitive.mode() {
        Mode::Triangles => corners.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
        Mode::TriangleStrip => {
            let turned = |(index, c): (usize, &[u32])| {
                if index % 2 == 0 { [c[0], c[1], c[2]] } else { [c[1], c[0], c[2]] }
            };
            corners.windows(3).enumerate().map(turned).collect()
        }
        _ => corners.windows(2).skip(1).map(|c| [corners[0], c[0], c[1]]).collect(),
    };

    let matching = |length: usize| if length == positions.len() { Ok(()) } else { Err(damaged()) };
    let normals = match primitive.get(&Semantic::Normals) {
        Some(accessor) => {
            let normals = floats::<3>(&accessor, blob)?;
            matching(normals.len())?;
            normals.into_iter().map(|n| Vec3::from(n).direction().unwrap_or(Vec3::UP)).collect()
        }
        None => geometry::normals(&positions, &triangles),
    };
    let uvs = match primitive.get(&Semantic::TexCoords(0)) {
        Some(accessor) => {
            let uvs = floats::<2>(&accessor, blob)?;
            matching(uvs.len())?;
            uvs.into_iter()
                .map(|uv| uv.map(|value| if value.is_finite() { value } else { 0.0 }))
                .collect()
        }
        None => Vec::new(),
    };
    let tangents = match primitive.get(&Semantic::Tangents) {
        Some(accessor) => {
            let tangents = floats::<4>(&accessor, blob)?;
            matching(tangents.len())?;
            let tidy = |(index, [x, y, z, sign]): (usize, [f32; 4])| {
                let along = vec3(x, y, z).direction().unwrap_or(Vec3::ZERO);
                // Without a usable direction, the shader leaves out the normal texture.
                let across = along - normals[index] * normals[index].dot(along);
                let Some(along) = across.direction() else { return [0.0; 4] };
                [along.x, along.y, along.z, if sign < 0.0 { -1.0 } else { 1.0 }]
            };
            tangents.into_iter().enumerate().map(tidy).collect()
        }
        None if uvs.is_empty() => Vec::new(),
        None => geometry::tangents(&positions, &normals, &uvs, &triangles),
    };
    Ok(Some(Surface { positions, normals, tangents, uvs, triangles }))
}

impl Surface {
    /// Moves the surface to its place in the world.
    fn place(&mut self, place: &Mat4) -> Result<(), LoadError> {
        let for_normals = place.for_normals().ok_or_else(|| invalid("a part of it has no size"))?;
        let mirrored = place.mirrors();
        for position in &mut self.positions {
            *position = place.point(*position);
            if !position.is_finite() {
                return Err(damaged());
            }
        }
        for normal in &mut self.normals {
            *normal = for_normals.vector(*normal).direction().unwrap_or(Vec3::UP);
        }
        for tangent in &mut self.tangents {
            let [x, y, z, sign] = *tangent;
            let along = place.vector(vec3(x, y, z)).direction().unwrap_or(Vec3::ZERO);
            // In a mirror the upper edge of the texture changes sides.
            *tangent = [along.x, along.y, along.z, if mirrored { -sign } else { sign }];
        }
        if mirrored {
            // Keeps the outside outside.
            self.triangles.iter_mut().for_each(|triangle| triangle.swap(1, 2));
        }
        Ok(())
    }

    /// Moves a surface that hangs on bones to where they hold it in rest. Vertices that follow
    /// no bone go to the `place` of the node.
    fn hold(&mut self, follows: &[Follow], skin: &Skin, place: &Mat4) -> Result<(), LoadError> {
        let mut mirrored = 0;
        for (index, follow) in follows.iter().enumerate() {
            let held = if follow.is_bound() {
                let joints = follow.joints.iter().map(|joint| skin.holds[*joint as usize]);
                Mat4::blend(joints.zip(follow.weights))
            } else {
                *place
            };
            let position = held.point(self.positions[index]);
            if !position.is_finite() {
                return Err(damaged());
            }
            self.positions[index] = position;
            let for_normals = held.for_normals().unwrap_or(Mat4::IDENTITY);
            let normal = for_normals.vector(self.normals[index]);
            self.normals[index] = normal.direction().unwrap_or(Vec3::UP);
            mirrored += usize::from(held.mirrors());
            if let Some([x, y, z, _]) = self.tangents.get_mut(index) {
                let along = held.vector(vec3(*x, *y, *z)).direction().unwrap_or(Vec3::ZERO);
                (*x, *y, *z) = (along.x, along.y, along.z);
            }
        }
        if mirrored * 2 > follows.len() {
            self.tangents.iter_mut().for_each(|tangent| tangent[3] = -tangent[3]);
            self.triangles.iter_mut().for_each(|triangle| triangle.swap(1, 2));
        }
        Ok(())
    }
}

/// A level while it is put together.
#[derive(Default)]
pub struct Shape {
    pub mesh: Mesh,
    /// In a character: the bone for everything that follows no other.
    root: Option<u32>,
    triangles: usize,
    /// Vertices as the file counts them, where triangles share their corners.
    vertices: usize,
    low: Option<Vec3>,
    high: Option<Vec3>,
}

impl Shape {
    /// A level of a character whose skeleton has the bone `root`, or of a model without one.
    fn following(root: Option<u32>) -> Self {
        Self { root, ..Self::default() }
    }

    pub fn add(&mut self, surface: &Surface, material: usize) {
        self.add_following(surface, material, None);
    }

    /// `follows` names the bones of every vertex of the surface.
    fn add_following(&mut self, surface: &Surface, material: usize, follows: Option<&[Follow]>) {
        let first = self.corners();
        let bytes = &mut self.mesh.vertices;
        bytes.reserve(surface.triangles.len() * 3 * MESH_VERTEX);
        for corner in surface.triangles.iter().flatten().map(|corner| *corner as usize) {
            let tangent = surface.tangents.get(corner).copied().unwrap_or_default();
            let uv = surface.uvs.get(corner).copied().unwrap_or_default();
            push(bytes, &surface.positions[corner].array());
            push(bytes, &surface.normals[corner].array());
            push(bytes, &tangent);
            push(bytes, &uv);
        }
        if let Some(root) = self.root {
            let bytes = &mut self.mesh.skin;
            bytes.reserve(surface.triangles.len() * 3 * SKIN_VERTEX);
            for corner in surface.triangles.iter().flatten().map(|corner| *corner as usize) {
                let follow = follows.and_then(|follows| follows.get(corner)).copied();
                let follow = follow.filter(Follow::is_bound).unwrap_or(Follow::only(root));
                // A skeleton has at most as many bones as a byte can count.
                bytes.extend(follow.joints.map(|joint| joint as u8));
                push(bytes, &follow.weights);
            }
        }
        self.mesh.parts.push(Part { first, count: self.corners() - first, material });
        self.triangles += surface.triangles.len();
        self.vertices += surface.positions.len();
        for position in &surface.positions {
            self.low = Some(self.low.map_or(*position, |low| low.min(*position)));
            self.high = Some(self.high.map_or(*position, |high| high.max(*position)));
        }
    }

    fn append(&mut self, other: &Shape) {
        let first = self.corners();
        self.mesh.vertices.extend_from_slice(&other.mesh.vertices);
        self.mesh.skin.extend_from_slice(&other.mesh.skin);
        let moved = other.mesh.parts.iter().map(|part| Part { first: part.first + first, ..*part });
        self.mesh.parts.extend(moved);
        self.triangles += other.triangles;
        self.vertices += other.vertices;
        self.low = self.low.zip(other.low).map(|(a, b)| a.min(b)).or(self.low).or(other.low);
        self.high = self.high.zip(other.high).map(|(a, b)| a.max(b)).or(self.high).or(other.high);
    }

    fn corners(&self) -> u32 {
        (self.mesh.vertices.len() / MESH_VERTEX) as u32
    }

    /// Tells the bones how far their surface reaches.
    fn reaches(&self, skeleton: &mut Skeleton) {
        let corners = self.mesh.vertices.chunks_exact(MESH_VERTEX);
        for (corner, skin) in corners.zip(self.mesh.skin.chunks_exact(SKIN_VERTEX)) {
            let position = position(corner);
            for slot in 0..4 {
                let weight = &skin[4 + slot * 4..][..4];
                if f32::from_le_bytes([weight[0], weight[1], weight[2], weight[3]]) > 0.0 {
                    skeleton.reaches(usize::from(skin[slot]), position);
                }
            }
        }
    }

    pub fn level(&self) -> Level {
        let size = self.high.zip(self.low).map_or(Vec3::ZERO, |(high, low)| high - low);
        Level { triangles: self.triangles, vertices: self.vertices, size: size.array() }
    }
}

fn push(bytes: &mut Vec<u8>, numbers: &[f32]) {
    numbers.iter().for_each(|number| bytes.extend_from_slice(&number.to_le_bytes()));
}

/// The ball that the camera fits into the viewer, and the height of the ground. The ball lies
/// around the most detailed level and is wide enough for the collision shapes, which reach
/// a little past the model they wrap.
pub fn bounds(shape: &Shape, hulls: &[(u32, Surface)]) -> Result<Stand, LoadError> {
    let (low, high) = shape.low.zip(shape.high).ok_or_else(damaged)?;
    let centre = (low + high) * 0.5;
    let corners = shape.mesh.vertices.chunks_exact(MESH_VERTEX).map(position);
    let wrapped = hulls.iter().flat_map(|(_, hull)| hull.positions.iter().copied());
    let radius =
        corners.chain(wrapped).map(|corner| (corner - centre).length()).fold(0.0, f32::max);
    if !(radius.is_finite() && radius > 1e-9) {
        return Err(invalid("it has no size"));
    }
    Ok(Stand { subject: Subject { centre, radius }, ground: low.y })
}

/// Where a corner of a mesh is, from its bytes.
pub fn position(corner: &[u8]) -> Vec3 {
    let number = |at: usize| {
        f32::from_le_bytes([corner[at], corner[at + 1], corner[at + 2], corner[at + 3]])
    };
    vec3(number(0), number(4), number(8))
}

/// Turns the collision shapes into coloured triangles that know their outlines.
fn hull_triangles(hulls: &[(u32, Surface)]) -> Hulls {
    let mut vertices = Vec::new();
    for (index, (_, surface)) in hulls.iter().enumerate() {
        let colour = hull_colour(index);
        let edges = geometry::edges(&surface.positions, &surface.triangles);
        vertices.reserve(surface.triangles.len() * 3 * HULL_VERTEX);
        for (triangle, edges) in surface.triangles.iter().zip(edges) {
            for corner in 0..3 {
                let distances: [f32; 3] =
                    std::array::from_fn(
                        |side| {
                            if side == corner || !edges[side] { 1.0 } else { 0.0 }
                        },
                    );
                push(&mut vertices, &surface.positions[triangle[corner] as usize].array());
                push(&mut vertices, &distances);
                push(&mut vertices, &colour);
            }
        }
    }
    Hulls { vertices, shapes: hulls.len() }
}

/// Clear colours that differ as much as possible from one shape to the next: steps of the
/// golden angle around the colour wheel.
fn hull_colour(index: usize) -> [f32; 3] {
    let hue = (0.52 + index as f32 * 0.618_034).fract() * 6.0;
    let channel = |shift: f32| {
        let k = (shift + hue) % 6.0;
        1.0 - 0.75 * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [channel(5.0), channel(3.0), channel(1.0)]
}

/// The materials that are in use, each read once.
#[derive(Default)]
struct Materials {
    list: Vec<Material>,
    /// From the number in the file, or `None` for a part without a material.
    found: HashMap<Option<usize>, usize>,
    textures: Textures,
}

impl Materials {
    fn index(
        &mut self,
        primitive: &Primitive<'_>,
        document: &Document,
    ) -> Result<usize, LoadError> {
        let material = primitive.material();
        if let Some(index) = self.found.get(&material.index()) {
            return Ok(*index);
        }
        let surface = material.pbr_metallic_roughness();
        let mut read = Material::default();
        if material.index().is_some() {
            let number = |value: f32, low: f32, high: f32| {
                if value.is_finite() { value.clamp(low, high) } else { high.min(1.0) }
            };
            read.colour = surface.base_color_factor().map(|value| number(value, 0.0, 1.0));
            read.metallic = number(surface.metallic_factor(), 0.0, 1.0);
            read.roughness = number(surface.roughness_factor(), 0.0, 1.0);
            read.both_sides = material.double_sided();
            let textures = &mut self.textures;
            if let Some(info) = surface.base_color_texture() {
                read.maps.colour = Some(textures.index(&info.texture(), true, document)?);
            }
            if let Some(info) = surface.metallic_roughness_texture() {
                read.maps.surface = Some(textures.index(&info.texture(), false, document)?);
            }
            if let Some(normal) = material.normal_texture() {
                read.maps.normal = Some(textures.index(&normal.texture(), false, document)?);
                read.relief = number(normal.scale(), -8.0, 8.0);
            }
            if let Some(occlusion) = material.occlusion_texture() {
                read.maps.occlusion =
                    Some(textures.index(&occlusion.texture(), false, document)?);
                read.occlusion = number(occlusion.strength(), 0.0, 1.0);
            }
        } else {
            // What glTF asks for without a material is a mirror; a plain grey shows the shape.
            (read.colour, read.metallic, read.roughness) = ([0.6, 0.6, 0.6, 1.0], 0.0, 0.6);
        }
        self.list.push(read);
        self.found.insert(material.index(), self.list.len() - 1);
        Ok(self.list.len() - 1)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// The models of the engine carry tangents. Ours, computed for a file without them, have
    /// to run the same way. The side of the green channel is the choice of whoever made the
    /// texture and is told by the sign: the engine paints green downwards in its pictures and
    /// says so on every corner, where glTF expects upwards from a file without tangents.
    #[test]
    fn computed_tangents_agree_with_those_of_the_engine() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/feasibility/chest.glb");
        let Ok(bytes) = std::fs::read(&path) else {
            eprintln!("skipped: {} is not there", path.display());
            return;
        };
        let Gltf { document, blob } = Gltf::from_slice_without_validation(&bytes).unwrap();
        let primitive = document.meshes().next().unwrap().primitives().next().unwrap();
        let mut budget = usize::MAX;
        let surface = surface(&primitive, &blob.unwrap(), &mut budget).unwrap().unwrap();
        let computed = geometry::tangents(
            &surface.positions,
            &surface.normals,
            &surface.uvs,
            &surface.triangles,
        );
        let (mut same_way, mut same_side) = (0, 0);
        for (ours, theirs) in computed.iter().zip(&surface.tangents) {
            let along = vec3(ours[0], ours[1], ours[2]).dot(vec3(theirs[0], theirs[1], theirs[2]));
            same_way += usize::from(along > 0.9);
            same_side += usize::from(ours[3] == theirs[3]);
        }
        let count = computed.len();
        eprintln!("same way: {same_way} of {count}, same side: {same_side} of {count}");
        assert!(same_way * 100 > count * 95, "{same_way} of {count}");
        let mixed = same_side.min(count - same_side);
        assert!(mixed * 100 < count * 2, "{mixed} of {count} corners disagree with the others");
    }
}
