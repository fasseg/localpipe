//! Invented objects for the demo: turned shapes such as lanterns and vases, as a picture and as a
//! small GLB. The same seed gives the same object in both.

use std::f32::consts::TAU;
use std::io::Cursor;

use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use lp_core::rig::Bone;
use serde_json::{Value, json};

pub const BACKGROUND: [u8; 3] = [226, 226, 224];
/// Relative heights at which the outline changes, and how the radius at each of them may vary.
const HEIGHTS: [f32; 9] = [0.0, 0.05, 0.09, 0.3, 0.52, 0.7, 0.8, 0.9, 1.0];
const RADII: [(f32, f32); 9] = [
    (0.24, 0.32),
    (0.24, 0.32),
    (0.12, 0.2),
    (0.18, 0.34),
    (0.2, 0.36),
    (0.16, 0.3),
    (0.08, 0.14),
    (0.12, 0.18),
    (0.02, 0.05),
];
const MATERIALS: [[u8; 3]; 6] =
    [[138, 92, 56], [96, 104, 112], [176, 134, 62], [92, 122, 104], [156, 84, 70], [84, 98, 134]];

pub struct Object {
    radii: [f32; 9],
    colours: [[u8; 3]; 3],
}

impl Object {
    pub fn new(seed: u32) -> Self {
        let random = |n: u32| {
            let mut x = seed.wrapping_mul(0x9e37_79b9) ^ n.wrapping_mul(0x85eb_ca6b);
            x = (x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d);
            (x ^ (x >> 13)) as f32 / u32::MAX as f32
        };
        let radii = std::array::from_fn(|i| {
            let (low, high) = RADII[i];
            low + (high - low) * random(i as u32)
        });
        let first = (random(20) * 5.99) as usize;
        let colours = [0, 1, 3].map(|step| MATERIALS[(first + step) % MATERIALS.len()]);
        Self { radii, colours }
    }

    /// For an object that is `1` high.
    fn radius(&self, height: f32) -> f32 {
        let above = HEIGHTS.iter().position(|known| *known > height).unwrap_or(HEIGHTS.len() - 1);
        let below = above - 1;
        let share = (height - HEIGHTS[below]) / (HEIGHTS[above] - HEIGHTS[below]);
        let smooth = share * share * (3.0 - 2.0 * share);
        self.radii[below] + (self.radii[above] - self.radii[below]) * smooth
    }

    fn colour(&self, height: f32) -> [u8; 3] {
        self.colours[match height {
            0.09..0.7 => 0,
            0.7..0.9 => 2,
            _ => 1,
        }]
    }

    /// In front of a plain background. `noise` from 1 to 0 imitates an unfinished picture.
    pub fn picture(&self, width: u32, height: u32, noise: f32) -> RgbImage {
        let tall = height as f32 * 0.8;
        RgbImage::from_fn(width.max(1), height.max(1), |x, y| {
            let up = (height as f32 * 0.9 - y as f32) / tall;
            let side = (x as f32 - width as f32 / 2.0) / tall;
            let pixel = if (0.0..1.0).contains(&up) && side.abs() < self.radius(up) {
                let across = side / self.radius(up);
                // Light from the upper left.
                let light = 0.45 + 0.65 * (1.0 - (across + 0.35).powi(2) / 1.9).max(0.0);
                self.colour(up).map(|c| f32::from(c) * light)
            } else {
                BACKGROUND.map(f32::from)
            };
            unfinished(pixel, (x, y), noise)
        })
    }

    /// A model that is `height` metres high. `parts` are its meshes in the order of the file.
    pub fn glb(&self, height: f32, stands: bool, pale: bool, parts: &[Part]) -> Vec<u8> {
        let mut file = File::default();
        for part in parts {
            file.add(&part.name, &self.mesh(part.segments, height, stands), 0);
        }
        let images = self.images(pale).map(|image| file.image(&image));
        file.finish(&images)
    }

    /// Colours, and roughness with metal.
    pub fn images(&self, pale: bool) -> [RgbImage; 2] {
        let side = if pale { 128 } else { 256 };
        let colour = RgbImage::from_fn(side, side, |_, y| {
            let up = 1.0 - (y as f32 + 0.5) / side as f32;
            Rgb(self.colour(up).map(|c| if pale { c / 2 + 90 } else { c }))
        });
        let surface = RgbImage::from_fn(side, side, |_, y| {
            let up = 1.0 - (y as f32 + 0.5) / side as f32;
            let metal = !(0.09..0.7).contains(&up);
            Rgb([255, if metal { 90 } else { 170 }, if metal { 230 } else { 0 }])
        });
        [colour, surface]
    }

    /// Fewer segments make it simpler.
    pub fn mesh(&self, segments: u32, height: f32, stands: bool) -> Mesh {
        let (around, up) = (segments, segments);
        let bottom = if stands { 0.0 } else { -height / 2.0 };
        let mut mesh = Mesh::default();
        for ring in 0..=up {
            let v = ring as f32 / up as f32;
            // The first and last ring close the shape.
            let radius = if ring == 0 || ring == up { 0.0 } else { self.radius(v) };
            let slope =
                (self.radius((v + 0.01).min(1.0)) - self.radius((v - 0.01).max(0.0))) / 0.02;
            for step in 0..=around {
                let u = step as f32 / around as f32;
                let (sin, cos) = (u * TAU).sin_cos();
                let (x, z) = (sin * radius * height, cos * radius * height);
                mesh.positions.push([x, bottom + v * height, z]);
                let length = (1.0 + slope * slope).sqrt();
                mesh.normals.push(match ring {
                    0 => [0.0, -1.0, 0.0],
                    _ if ring == up => [0.0, 1.0, 0.0],
                    _ => [sin / length, -slope / length, cos / length],
                });
                mesh.places.push([u, 1.0 - v]);
            }
        }
        for ring in 0..up {
            for step in 0..around {
                let a = ring * (around + 1) + step;
                let b = a + around + 1;
                mesh.indices.extend([a, a + 1, b, a + 1, b + 1, b]);
            }
        }
        mesh
    }
}

/// A pixel of a picture that still has `noise`, from 1 to 0.
pub fn unfinished(pixel: [f32; 3], (x, y): (u32, u32), noise: f32) -> Rgb<u8> {
    let grain = ((x * 7919) ^ (y * 104_729)) % 97;
    let grain = (grain as f32 / 97.0 - 0.5) * noise * 160.0;
    Rgb(pixel.map(|c| (c + (128.0 - c) * noise * 0.6 + grain).clamp(0.0, 255.0) as u8))
}

/// One mesh. Fewer segments make it simpler.
pub struct Part {
    pub name: String,
    pub segments: u32,
}

/// Triangles with their places in the texture.
#[derive(Default)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub places: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

/// A GLB while it is written.
#[derive(Default)]
pub struct File {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    meshes: Vec<Value>,
    nodes: Vec<Value>,
    /// Nodes that hang on no other.
    roots: Vec<usize>,
    skins: Vec<Value>,
}

impl File {
    fn view(&mut self, bytes: &[u8]) -> usize {
        self.views.push(json!({
            "buffer": 0, "byteOffset": self.data.len(), "byteLength": bytes.len()
        }));
        self.data.extend(bytes);
        self.data.resize(self.data.len().next_multiple_of(4), 0);
        self.views.len() - 1
    }

    fn floats<const N: usize>(&mut self, values: &[[f32; N]]) -> usize {
        let bytes: Vec<u8> = values.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.view(&bytes);
        let edge = |pick: fn(f32, f32) -> f32, start: f32| -> Vec<f32> {
            (0..N).map(|i| values.iter().map(|v| v[i]).fold(start, pick)).collect()
        };
        self.accessors.push(json!({
            "bufferView": view, "componentType": 5126, "count": values.len(),
            "type": format!("VEC{N}"),
            "min": edge(f32::min, f32::INFINITY), "max": edge(f32::max, f32::NEG_INFINITY)
        }));
        self.accessors.len() - 1
    }

    fn accessor(&mut self, bytes: &[u8], of: u32, count: usize, kind: &str) -> usize {
        let view = self.view(bytes);
        self.accessors.push(json!({
            "bufferView": view, "componentType": of, "count": count, "type": kind
        }));
        self.accessors.len() - 1
    }

    /// Bones that begin at these places, for [`File::add_bending`].
    pub fn skeleton(&mut self, heads: &[[f32; 3]; 23]) {
        let first = self.nodes.len();
        self.roots.push(first);
        for bone in Bone::ALL {
            let own = heads[bone as usize];
            let before = bone.parent().map_or([0.0; 3], |parent| heads[parent as usize]);
            let place: [f32; 3] = std::array::from_fn(|i| own[i] - before[i]);
            let children = Bone::ALL.into_iter().filter(|child| child.parent() == Some(bone));
            let children: Vec<usize> = children.map(|child| first + child as usize).collect();
            let mut node = json!({"name": bone.name(), "translation": place});
            if !children.is_empty() {
                node["children"] = json!(children);
            }
            self.nodes.push(node);
        }
        let back = heads.iter().flat_map(|[x, y, z]| {
            let column = |at: usize| std::array::from_fn(|i| if i == at { 1.0 } else { 0.0 });
            let columns: [[f32; 4]; 4] = [column(0), column(1), column(2), [-x, -y, -z, 1.0]];
            columns.into_iter().flatten()
        });
        let bytes: Vec<u8> = back.flat_map(f32::to_le_bytes).collect();
        let back = self.accessor(&bytes, 5126, heads.len(), "MAT4");
        let joints: Vec<usize> = (first..first + heads.len()).collect();
        self.skins.push(json!({"joints": joints, "skeleton": first, "inverseBindMatrices": back}));
    }

    /// A mesh that follows the skeleton: for every vertex four bones, and how much it follows each.
    pub fn add_bending(
        &mut self,
        name: &str,
        mesh: &Mesh,
        material: usize,
        weights: &[[(u8, f32); 4]],
    ) {
        self.add(name, mesh, material);
        let bones: Vec<u8> = weights.iter().flatten().map(|(bone, _)| *bone).collect();
        let bones = self.accessor(&bones, 5121, weights.len(), "VEC4");
        let shares = weights.iter().flatten().flat_map(|(_, share)| share.to_le_bytes());
        let shares = self.accessor(&shares.collect::<Vec<u8>>(), 5126, weights.len(), "VEC4");
        if let (Some(mesh), Some(node)) = (self.meshes.last_mut(), self.nodes.last_mut()) {
            let attributes = &mut mesh["primitives"][0]["attributes"];
            (attributes["JOINTS_0"], attributes["WEIGHTS_0"]) = (json!(bones), json!(shares));
            node["skin"] = json!(self.skins.len() - 1);
        }
    }

    pub fn add(&mut self, name: &str, mesh: &Mesh, material: usize) {
        let bytes: Vec<u8> = mesh.indices.iter().flat_map(|index| index.to_le_bytes()).collect();
        let indices = self.accessor(&bytes, 5125, mesh.indices.len(), "SCALAR");
        let attributes = json!({
            "POSITION": self.floats(&mesh.positions),
            "NORMAL": self.floats(&mesh.normals),
            "TEXCOORD_0": self.floats(&mesh.places)
        });
        self.roots.push(self.nodes.len());
        self.nodes.push(json!({"name": name, "mesh": self.meshes.len()}));
        self.meshes.push(json!({
            "name": name,
            "primitives": [{"attributes": attributes, "indices": indices, "material": material}]
        }));
    }

    pub fn image(&mut self, image: &RgbImage) -> Value {
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, ImageFormat::Png).expect("writing into memory cannot fail");
        json!({"bufferView": self.view(png.get_ref()), "mimeType": "image/png"})
    }

    /// Every material has two pictures: its colours, and its roughness and metal.
    pub fn finish(self, images: &[Value]) -> Vec<u8> {
        let textures: Vec<Value> =
            (0..images.len()).map(|source| json!({"source": source})).collect();
        let material = |first: usize| {
            json!({"pbrMetallicRoughness": {
                "baseColorTexture": {"index": first},
                "metallicRoughnessTexture": {"index": first + 1}
            }})
        };
        let materials: Vec<Value> = (0..images.len()).step_by(2).map(material).collect();
        let mut text = json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": self.roots}],
            "nodes": self.nodes,
            "meshes": self.meshes,
            "accessors": self.accessors,
            "bufferViews": self.views,
            "buffers": [{"byteLength": self.data.len()}],
            "images": images,
            "textures": textures,
            "materials": materials
        });
        if !self.skins.is_empty() {
            text["skins"] = json!(self.skins);
        }
        let mut text = text.to_string().into_bytes();
        text.resize(text.len().next_multiple_of(4), b' ');
        let number = |value: usize| (value as u32).to_le_bytes();
        let total = 12 + 8 + text.len() + 8 + self.data.len();
        [
            b"glTF".as_slice(),
            &number(2),
            &number(total),
            &number(text.len()),
            b"JSON",
            &text,
            &number(self.data.len()),
            b"BIN\0",
            &self.data,
        ]
        .concat()
    }
}

/// Makes everything transparent that looks like the upper left corner.
pub fn cut_out(image: &RgbImage) -> RgbaImage {
    let background = image.get_pixel(0, 0).0;
    RgbaImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b] = image.get_pixel(x, y).0;
        let far = [r, g, b].iter().zip(background).any(|(c, other)| c.abs_diff(other) > 12);
        Rgba([r, g, b, if far { 255 } else { 0 }])
    })
}
