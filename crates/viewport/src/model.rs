//! A model as the viewer keeps it in memory: ready for the graphics card, in metres, with Y up.

use std::fmt;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use image::RgbaImage;

use crate::Level;
use crate::camera::Subject;
use crate::gpu;
use crate::skeleton::Skeleton;
use crate::tree::Tree;

/// Bytes of one corner of a triangle of a mesh: position, normal, tangent with its sign, and
/// texture coordinates, all as `f32`.
pub const MESH_VERTEX: usize = 48;
/// Bytes of one corner of a triangle of a collision shape: position, distances to the three
/// sides (see [`Hulls`]), and colour.
pub const HULL_VERTEX: usize = 36;
/// Bytes of one corner of a triangle in the skin of a character: the numbers of four bones as
/// bytes, and how much the corner follows each of them as `f32`.
pub const SKIN_VERTEX: usize = 20;

pub struct Data {
    /// Tells models apart in the memory of the graphics card.
    pub id: u64,
    pub levels: Vec<Level>,
    /// One for every level, in the same order.
    pub meshes: Vec<Mesh>,
    pub hulls: Hulls,
    pub materials: Vec<Material>,
    /// Shared by all levels.
    pub textures: Vec<Texture>,
    /// One for every level. The levels of a file all have the same, so that the camera stays
    /// where it is from one to the next; the bodies of a material differ in size.
    pub stands: Vec<Stand>,
    /// Of a character.
    pub skeleton: Option<Skeleton>,
    /// For lines of sight, one for every level, each built when it is first needed.
    pub trees: Vec<OnceLock<Tree>>,
    /// The copy on the graphics device that renders pictures. It lives as long as the model.
    pub offscreen: OnceLock<gpu::Model>,
}

impl Data {
    pub fn next_id() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// Empty places for the trees of so many levels.
    pub fn trees(levels: usize) -> Vec<OnceLock<Tree>> {
        (0..levels).map(|_| OnceLock::new()).collect()
    }

    /// Of the level that is shown for this number.
    pub fn stand(&self, level: usize) -> Stand {
        self.stands[level.min(self.stands.len() - 1)]
    }

    /// The triangles of the level that is shown for this number, sorted for lines of sight.
    /// The first call for a level takes a moment.
    pub fn tree(&self, level: usize) -> &Tree {
        let level = level.min(self.meshes.len() - 1);
        self.trees[level].get_or_init(|| Tree::new(&self.meshes[level].vertices))
    }
}

impl fmt::Debug for Data {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Data")
            .field("id", &self.id)
            .field("levels", &self.levels)
            .finish_non_exhaustive()
    }
}

/// Where a level is in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stand {
    /// What the camera fits into the viewer.
    pub subject: Subject,
    /// The height at which the ground is drawn.
    pub ground: f32,
}

/// The triangles of one level, three corners each, not shared between triangles: the outlines
/// of the wireframe need to know for every corner which one of its triangle it is.
#[derive(Default)]
pub struct Mesh {
    /// [`MESH_VERTEX`] bytes per corner.
    pub vertices: Vec<u8>,
    /// [`SKIN_VERTEX`] bytes per corner in a model with a skeleton, otherwise empty.
    pub skin: Vec<u8>,
    pub parts: Vec<Part>,
}

/// Corners that are drawn with the same material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub first: u32,
    pub count: u32,
    /// Index into [`Data::materials`].
    pub material: usize,
}

/// All collision shapes as triangles. Every corner carries a distance to each side of its
/// triangle: 0 on the side and 1 in the opposite corner, or 1 everywhere for a side that only
/// cuts a flat face in two and must not show as an outline.
#[derive(Default)]
pub struct Hulls {
    /// [`HULL_VERTEX`] bytes per corner.
    pub vertices: Vec<u8>,
    pub shapes: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub colour: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// Strength of the normal texture.
    pub relief: f32,
    /// Strength of the occlusion texture.
    pub occlusion: f32,
    /// Whether the inside is shown too. In a closed model it is hidden, or it would show through
    /// where a thin wall lost triangles.
    pub both_sides: bool,
    /// Indices into [`Data::textures`].
    pub maps: Maps,
}

impl Default for Material {
    fn default() -> Self {
        let colour = [1.0; 4];
        let maps = Maps::default();
        Self {
            colour,
            metallic: 1.0,
            roughness: 1.0,
            relief: 1.0,
            occlusion: 1.0,
            both_sides: true,
            maps,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Maps {
    pub colour: Option<usize>,
    /// Roughness in green and metallic in blue.
    pub surface: Option<usize>,
    pub normal: Option<usize>,
    /// In red.
    pub occlusion: Option<usize>,
}

pub struct Texture {
    pub pixels: RgbaImage,
    /// Whether the values are colours for the eye (sRGB) and not measurements.
    pub colour: bool,
    /// What happens outside of the picture, across and down.
    pub wrap: [Wrap; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wrap {
    Repeat,
    Mirror,
    Clamp,
}
