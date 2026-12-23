//! Tests of the whole crate, and the models they are made with.

mod joints;
mod load;
mod material;
mod pictures;
mod rig;
mod widget;

use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};
use lp_core::rig::Bone;

use crate::Model;
use crate::math::{Vec3, vec3};

/// The triangles of a shape, as a file stores them.
#[derive(Default, Clone)]
pub struct Shape {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub triangles: Vec<u32>,
}

impl Shape {
    pub fn without_normals(mut self) -> Self {
        self.normals.clear();
        self
    }

    pub fn without_uvs(mut self) -> Self {
        self.uvs.clear();
        self
    }

    pub fn moved(mut self, by: [f32; 3]) -> Self {
        for position in &mut self.positions {
            *position = (Vec3::from(*position) + Vec3::from(by)).array();
        }
        self
    }

    /// Both shapes as one.
    pub fn with(mut self, other: &Self) -> Self {
        let first = self.positions.len() as u32;
        self.positions.extend(&other.positions);
        self.normals.extend(&other.normals);
        self.uvs.extend(&other.uvs);
        self.triangles.extend(other.triangles.iter().map(|corner| corner + first));
        self
    }
}

/// A tube of the given radius around the axis from left to right, closed at both ends, which
/// are at `-length / 2` and `length / 2`.
pub fn tube(length: f32, radius: f32, sides: u32) -> Shape {
    let mut shape = Shape::default();
    for side in 0..=sides {
        let around = std::f32::consts::TAU * side as f32 / sides as f32;
        let normal = [0.0, around.cos(), around.sin()];
        for end in [-0.5, 0.5] {
            shape.positions.push([end * length, normal[1] * radius, normal[2] * radius]);
            shape.normals.push(normal);
            shape.uvs.push([side as f32 / sides as f32, end + 0.5]);
        }
    }
    for side in 0..sides {
        let first = side * 2;
        shape.triangles.extend([first, first + 3, first + 1, first, first + 2, first + 3]);
    }
    for end in [-0.5_f32, 0.5] {
        let middle = shape.positions.len() as u32;
        shape.positions.push([end * length, 0.0, 0.0]);
        shape.normals.push([end.signum(), 0.0, 0.0]);
        shape.uvs.push([0.5, 0.5]);
        for side in 0..sides {
            let (one, next) =
                (side * 2 + u32::from(end > 0.0), side * 2 + 2 + u32::from(end > 0.0));
            let lid = if end > 0.0 { [middle, one, next] } else { [middle, next, one] };
            shape.triangles.extend(lid);
        }
    }
    shape
}

/// A ball of radius 0.5 around the origin with `rings * rings * 4` triangles. The texture
/// wraps around it once, with its top at the upper pole.
pub fn ball(rings: u32) -> Shape {
    let segments = rings * 2;
    let mut shape = Shape::default();
    for ring in 0..=rings {
        let down = std::f32::consts::PI * ring as f32 / rings as f32;
        for segment in 0..=segments {
            let around = std::f32::consts::TAU * segment as f32 / segments as f32;
            // Seen from the front, the texture runs from left to right.
            let normal = vec3(-down.sin() * around.sin(), down.cos(), -down.sin() * around.cos());
            shape.normals.push(normal.array());
            shape.positions.push((normal * 0.5).array());
            shape.uvs.push([segment as f32 / segments as f32, ring as f32 / rings as f32]);
        }
    }
    for ring in 0..rings {
        for segment in 0..segments {
            let first = ring * (segments + 1) + segment;
            let below = first + segments + 1;
            shape.triangles.extend([first, below, first + 1, first + 1, below, below + 1]);
        }
    }
    shape
}

/// A box around the origin, every face with its own corners.
pub fn block(size: [f32; 3]) -> Shape {
    let mut shape = Shape::default();
    for axis in 0..3 {
        for side in [-1.0, 1.0] {
            let first = shape.positions.len() as u32;
            let mut normal = [0.0; 3];
            normal[axis] = side;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let mut corner = [0.0; 3];
                corner[axis] = side * size[axis] / 2.0;
                corner[(axis + 1) % 3] = a * side * size[(axis + 1) % 3] / 2.0;
                corner[(axis + 2) % 3] = b * size[(axis + 2) % 3] / 2.0;
                shape.positions.push(corner);
                shape.normals.push(normal);
                shape.uvs.push([(a + 1.0) / 2.0, (b + 1.0) / 2.0]);
            }
            shape.triangles.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
        }
    }
    shape
}

/// A square of side 1 that faces the viewer in front of the model, with the texture upright.
pub fn wall() -> Shape {
    Shape {
        positions: vec![[-0.5, 0.5, 0.0], [0.5, 0.5, 0.0], [0.5, -0.5, 0.0], [-0.5, -0.5, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        triangles: vec![0, 3, 2, 0, 2, 1],
    }
}

/// Puts a GLB together piece by piece. The lists hold JSON and can be changed at will to
/// build files that are wrong in a certain way.
#[derive(Default)]
pub struct Glb {
    pub data: Vec<u8>,
    pub views: Vec<String>,
    pub accessors: Vec<String>,
    pub meshes: Vec<String>,
    pub nodes: Vec<String>,
    pub materials: Vec<String>,
    pub images: Vec<String>,
    pub textures: Vec<String>,
    pub skins: Vec<String>,
    /// More members for the top level, each ending with a comma.
    pub extra: String,
}

impl Glb {
    pub fn view(&mut self, bytes: &[u8]) -> usize {
        self.data.resize(self.data.len().next_multiple_of(4), 0);
        let (offset, length) = (self.data.len(), bytes.len());
        self.data.extend_from_slice(bytes);
        self.views.push(format!(r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{length}}}"#));
        self.views.len() - 1
    }

    pub fn vectors<const N: usize>(&mut self, values: &[[f32; N]]) -> usize {
        let bytes: Vec<u8> =
            values.iter().flatten().flat_map(|number| number.to_le_bytes()).collect();
        let view = self.view(&bytes);
        let (count, kind) = (values.len(), ["SCALAR", "VEC2", "VEC3", "VEC4"][N - 1]);
        let bounds = if N == 3 { r#","min":[-9,-9,-9],"max":[9,9,9]"# } else { "" };
        self.accessors.push(format!(
            r#"{{"bufferView":{view},"componentType":5126,"count":{count},"type":"{kind}"{bounds}}}"#
        ));
        self.accessors.len() - 1
    }

    /// An accessor of any kind: `component` is the number that glTF has for the type of its
    /// numbers, `kind` its word for how many of them belong together, `more` holds further
    /// members, each beginning with a comma.
    pub fn accessor(
        &mut self,
        bytes: &[u8],
        component: u32,
        count: usize,
        kind: &str,
        more: &str,
    ) -> usize {
        let view = self.view(bytes);
        self.accessors.push(format!(
            r#"{{"bufferView":{view},"componentType":{component},"count":{count},"type":"{kind}"{more}}}"#
        ));
        self.accessors.len() - 1
    }

    pub fn matrices(&mut self, values: &[[f32; 16]]) -> usize {
        let bytes: Vec<u8> =
            values.iter().flatten().flat_map(|number| number.to_le_bytes()).collect();
        self.accessor(&bytes, 5126, values.len(), "MAT4", "")
    }

    /// Adds a node for every bone of a character, each beginning where `head` says, and a skin
    /// with all of them, in the order of `Bone::ALL`. Returns the number of the skin.
    pub fn bones(&mut self, head: impl Fn(Bone) -> Vec3) -> usize {
        let first = self.nodes.len();
        let mut inverse = Vec::new();
        for bone in Bone::ALL {
            let from = bone.parent().map_or(Vec3::ZERO, &head);
            let [x, y, z] = (head(bone) - from).array();
            let children: Vec<String> = Bone::ALL
                .into_iter()
                .filter(|child| child.parent() == Some(bone))
                .map(|child| (first + child as usize).to_string())
                .collect();
            let children = if children.is_empty() {
                String::new()
            } else {
                format!(r#","children":[{}]"#, children.join(","))
            };
            self.nodes.push(format!(
                r#"{{"name":"{}","translation":[{x},{y},{z}]{children}}}"#,
                bone.name()
            ));
            inverse.push(crate::math::Mat4::moved(-head(bone)).array());
        }
        let inverse = self.matrices(&inverse);
        let joints: Vec<String> =
            (first..first + Bone::ALL.len()).map(|node| node.to_string()).collect();
        self.skins.push(format!(
            r#"{{"inverseBindMatrices":{inverse},"joints":[{}]}}"#,
            joints.join(",")
        ));
        self.skins.len() - 1
    }

    /// Like [`Glb::mesh`], for a mesh that hangs on a skin. `follows` names four bones for
    /// every vertex, and how much it follows each.
    pub fn skinned(
        &mut self,
        name: &str,
        shape: &Shape,
        skin: usize,
        follows: &[([u16; 4], [f32; 4])],
    ) -> usize {
        let bones: Vec<u8> = follows
            .iter()
            .flat_map(|(bones, _)| bones)
            .flat_map(|bone| bone.to_le_bytes())
            .collect();
        let bones = self.accessor(&bones, 5123, follows.len(), "VEC4", "");
        let weights: Vec<[f32; 4]> = follows.iter().map(|(_, weights)| *weights).collect();
        let weights = self.vectors(&weights);
        self.skinned_by(name, shape, skin, &format!(r#","JOINTS_0":{bones},"WEIGHTS_0":{weights}"#))
    }

    /// Like [`Glb::mesh`], with a skin and more attributes, each beginning with a comma.
    pub fn skinned_by(
        &mut self,
        name: &str,
        shape: &Shape,
        skin: usize,
        attributes: &str,
    ) -> usize {
        let mesh = self.mesh(name, shape, None, &format!(r#""skin":{skin},"#));
        let all = format!(r#"{attributes}}},"indices""#);
        self.meshes[mesh] = self.meshes[mesh].replacen(r#"},"indices""#, &all, 1);
        mesh
    }

    pub fn indices(&mut self, values: &[u32]) -> usize {
        let bytes: Vec<u8> = values.iter().flat_map(|index| index.to_le_bytes()).collect();
        let view = self.view(&bytes);
        let count = values.len();
        self.accessors.push(format!(
            r#"{{"bufferView":{view},"componentType":5125,"count":{count},"type":"SCALAR"}}"#
        ));
        self.accessors.len() - 1
    }

    /// Adds a mesh and a node that shows it. `place` holds more members for the node, such
    /// as `"translation":[1,0,0],`.
    pub fn mesh(
        &mut self,
        name: &str,
        shape: &Shape,
        material: Option<usize>,
        place: &str,
    ) -> usize {
        let mut attributes = format!(r#""POSITION":{}"#, self.vectors(&shape.positions));
        if !shape.normals.is_empty() {
            attributes += &format!(r#","NORMAL":{}"#, self.vectors(&shape.normals));
        }
        if !shape.uvs.is_empty() {
            attributes += &format!(r#","TEXCOORD_0":{}"#, self.vectors(&shape.uvs));
        }
        let indices = self.indices(&shape.triangles);
        let material = material.map(|index| format!(r#","material":{index}"#)).unwrap_or_default();
        self.meshes.push(format!(
            r#"{{"name":"{name}","primitives":[{{"attributes":{{{attributes}}},"indices":{indices}{material}}}]}}"#
        ));
        let mesh = self.meshes.len() - 1;
        self.nodes.push(format!(r#"{{{place}"mesh":{mesh}}}"#));
        mesh
    }

    /// A material without textures.
    pub fn material(&mut self, colour: [f32; 3], metallic: f32, roughness: f32) -> usize {
        let [r, g, b] = colour;
        self.materials.push(format!(
            r#"{{"pbrMetallicRoughness":{{"baseColorFactor":[{r},{g},{b},1],"metallicFactor":{metallic},"roughnessFactor":{roughness}}}}}"#
        ));
        self.materials.len() - 1
    }

    /// Adds a picture in the given format and a texture that shows it.
    pub fn texture(&mut self, picture: &RgbaImage, format: ImageFormat) -> usize {
        let mut encoded = Cursor::new(Vec::new());
        let plain = image::DynamicImage::ImageRgba8(picture.clone()).into_rgb8();
        plain.write_to(&mut encoded, format).unwrap();
        self.encoded_texture(&encoded.into_inner(), format.to_mime_type())
    }

    pub fn encoded_texture(&mut self, encoded: &[u8], kind: &str) -> usize {
        let view = self.view(encoded);
        self.images.push(format!(r#"{{"bufferView":{view},"mimeType":"{kind}"}}"#));
        self.textures.push(format!(r#"{{"source":{}}}"#, self.images.len() - 1));
        self.textures.len() - 1
    }

    /// The file has no scene, so all nodes that no other node names as its child are shown.
    pub fn file(&self) -> Vec<u8> {
        let mut json = format!(r#"{{{}"#, self.extra);
        let length = self.data.len();
        let lists = [
            ("buffers", vec![format!(r#"{{"byteLength":{length}}}"#)]),
            ("bufferViews", self.views.clone()),
            ("accessors", self.accessors.clone()),
            ("meshes", self.meshes.clone()),
            ("materials", self.materials.clone()),
            ("images", self.images.clone()),
            ("textures", self.textures.clone()),
            ("skins", self.skins.clone()),
            ("nodes", self.nodes.clone()),
        ];
        for (name, list) in lists.iter().filter(|(_, list)| !list.is_empty()) {
            json += &format!(r#""{name}":[{}],"#, list.join(","));
        }
        json += r#""asset":{"version":"2.0"}}"#;
        glb(&json, &self.data)
    }

    pub fn model(&self) -> Model {
        model(&self.file())
    }
}

/// A GLB from the text of its description and its data.
pub fn glb(json: &str, data: &[u8]) -> Vec<u8> {
    let mut json = json.as_bytes().to_vec();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut data = data.to_vec();
    data.resize(data.len().next_multiple_of(4), 0);
    let length = 12 + 8 + json.len() + if data.is_empty() { 0 } else { 8 + data.len() };
    let mut file = b"glTF".to_vec();
    file.extend(2u32.to_le_bytes());
    file.extend((length as u32).to_le_bytes());
    file.extend((json.len() as u32).to_le_bytes());
    file.extend(b"JSON");
    file.extend(json);
    if !data.is_empty() {
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(b"BIN\0");
        file.extend(data);
    }
    file
}

pub fn model(file: &[u8]) -> Model {
    Model(std::sync::Arc::new(crate::load::parse(file).expect("the model should load")))
}

/// One triangle in the ground, without normals, texture or material.
pub fn triangle_glb() -> Vec<u8> {
    let mut glb = Glb::default();
    let triangle = Shape {
        positions: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        triangles: vec![0, 1, 2],
        ..Shape::default()
    };
    glb.mesh("triangle", &triangle, None, "");
    glb.file()
}

/// A ball with one plain material.
pub fn plain_ball(colour: [f32; 3], metallic: f32, roughness: f32) -> Model {
    let mut glb = Glb::default();
    let material = glb.material(colour, metallic, roughness);
    glb.mesh("ball", &ball(32), Some(material), "");
    glb.model()
}

pub fn filled(width: u32, height: u32, colour: [u8; 3]) -> RgbaImage {
    RgbaImage::from_pixel(width, height, Rgba([colour[0], colour[1], colour[2], 255]))
}
