//! Reads the skins of a GLB: the bones of a character, and which of them every vertex follows.
//! As everywhere in a file, nothing is trusted.

use std::collections::HashMap;

use gltf::accessor::DataType;
use gltf::mesh::Semantic;
use gltf::{Document, Node, Primitive};
use lp_core::rig::Bone;

use crate::LoadError;
use crate::accessor::floats;
use crate::load::{Placed, damaged, invalid};
use crate::math::Mat4;
use crate::skeleton::{Joint, MAX_BONES, Skeleton};

/// For all skins of a file together. Characters have some dozen bones, or a few hundred with
/// a face.
const MAX_JOINTS: usize = 100_000;
/// A file may name more than four bones for a vertex, in further sets of four.
const MAX_SETS: u32 = 4;

/// The bones that a vertex follows, and how much. The weights add up to one, or all are zero
/// for a vertex that follows none.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Follow {
    pub joints: [u32; 4],
    pub weights: [f32; 4],
}

impl Follow {
    pub fn only(joint: u32) -> Self {
        Self { joints: [joint, 0, 0, 0], weights: [1.0, 0.0, 0.0, 0.0] }
    }

    /// Keeps the four strongest.
    fn add(&mut self, joint: u32, weight: f32) {
        let mut weakest = 0;
        for slot in 1..4 {
            if self.weights[slot] < self.weights[weakest] {
                weakest = slot;
            }
        }
        if weight > self.weights[weakest] {
            (self.joints[weakest], self.weights[weakest]) = (joint, weight);
        }
    }

    fn evened(mut self) -> Self {
        let sum: f32 = self.weights.iter().sum();
        if sum > 0.0 && sum.is_finite() {
            self.weights = self.weights.map(|weight| weight / sum);
            self
        } else {
            Self::default()
        }
    }

    pub fn is_bound(&self) -> bool {
        self.weights[0] + self.weights[1] + self.weights[2] + self.weights[3] > 0.0
    }
}

/// A skin that a mesh of the scene uses.
pub struct Skin {
    /// For every joint, from where the file keeps the surface to where the bone holds it in
    /// rest.
    pub holds: Vec<Mat4>,
    /// Whether its joints are those of [`Skins::skeleton`].
    pub poses: bool,
}

#[derive(Default)]
pub struct Skins {
    /// By their number in the file.
    used: HashMap<usize, Skin>,
    /// Of the first skin that has all bones of a character.
    pub skeleton: Option<Skeleton>,
}

impl Skins {
    pub fn read(
        document: &Document,
        blob: &[u8],
        placed: &[Placed<'_>],
    ) -> Result<Self, LoadError> {
        let mut wanted: Vec<usize> = placed
            .iter()
            .filter(|placed| placed.node.mesh().is_some())
            .filter_map(|placed| placed.node.skin().map(|skin| skin.index()))
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let mut skins = Self::default();
        if wanted.is_empty() {
            return Ok(skins);
        }

        let count = document.nodes().count();
        let (mut places, mut parents) = (vec![None; count], vec![None; count]);
        for Placed { node, place, parent } in placed {
            (places[node.index()], parents[node.index()]) = (Some(*place), *parent);
        }
        let mut budget = MAX_JOINTS;
        for skin in document.skins().filter(|skin| wanted.binary_search(&skin.index()).is_ok()) {
            budget = budget
                .checked_sub(skin.joints().count())
                .ok_or_else(|| invalid("it has more than a hundred thousand bones"))?;
            let joints: Vec<Node<'_>> = skin.joints().collect();
            // A bone outside of the scene is nowhere. Its meshes are shown as they are stored.
            let Some(rest) =
                joints.iter().map(|joint| places[joint.index()]).collect::<Option<Vec<Mat4>>>()
            else {
                continue;
            };
            let mut holds = rest.clone();
            if let Some(accessor) = skin.inverse_bind_matrices() {
                if accessor.data_type() != DataType::F32 {
                    return Err(damaged());
                }
                let inverse = floats::<16>(&accessor, blob)?;
                if inverse.len() < joints.len() {
                    return Err(damaged());
                }
                for (hold, inverse) in holds.iter_mut().zip(inverse) {
                    let mut columns = [[0.0; 4]; 4];
                    columns.iter_mut().flatten().zip(inverse).for_each(|(to, from)| *to = from);
                    *hold = *hold * Mat4(columns);
                }
            }
            if !holds.iter().all(Mat4::is_finite) {
                return Err(damaged());
            }
            let poses = skins.skeleton.is_none() && {
                skins.skeleton = skeleton(&joints, &rest, &parents);
                skins.skeleton.is_some()
            };
            skins.used.insert(skin.index(), Skin { holds, poses });
        }
        Ok(skins)
    }

    /// The skin that holds the mesh of a node.
    pub fn of(&self, node: &Node<'_>) -> Option<&Skin> {
        self.used.get(&node.skin()?.index())
    }
}

/// `None` if the joints are not the bones of a character. `rest` says where each joint is,
/// `parents` on which node every node of the file hangs.
fn skeleton(joints: &[Node<'_>], rest: &[Mat4], parents: &[Option<usize>]) -> Option<Skeleton> {
    if joints.len() > MAX_BONES {
        return None;
    }
    let named = |bone: Bone| joints.iter().position(|joint| joint.name() == Some(bone.name()));
    Bone::ALL.into_iter().try_for_each(|bone| named(bone).map(drop))?;

    let mut joint_of = HashMap::new();
    for (index, joint) in joints.iter().enumerate() {
        joint_of.entry(joint.index()).or_insert(index);
    }
    // Between two bones there may be nodes that are none.
    let parent = |joint: &Node<'_>| {
        let mut node = parents[joint.index()];
        while let Some(index) = node {
            if let Some(joint) = joint_of.get(&index) {
                return Some(*joint);
            }
            node = parents[index];
        }
        None
    };
    let joints = joints.iter().zip(rest).map(|(joint, rest)| Joint {
        parent: parent(joint),
        head: rest.origin(),
        reach: 0.0,
    });
    Skeleton::new(joints.collect(), named)
}

/// Which joints every vertex of a part follows, of a skin with `joints` of them. `None` for
/// a part that names none.
pub fn follows(
    primitive: &Primitive<'_>,
    blob: &[u8],
    vertices: usize,
    joints: usize,
) -> Result<Option<Vec<Follow>>, LoadError> {
    let mut follows = Vec::new();
    for set in 0..MAX_SETS {
        let (Some(named), Some(weights)) =
            (primitive.get(&Semantic::Joints(set)), primitive.get(&Semantic::Weights(set)))
        else {
            break;
        };
        let whole = matches!(named.data_type(), DataType::U8 | DataType::U16);
        let fractions = match weights.data_type() {
            DataType::F32 => true,
            DataType::U8 | DataType::U16 => weights.normalized(),
            _ => false,
        };
        if !whole || named.normalized() || !fractions {
            return Err(damaged());
        }
        let (named, weights) = (floats::<4>(&named, blob)?, floats::<4>(&weights, blob)?);
        if named.len() != vertices || weights.len() != vertices {
            return Err(damaged());
        }
        follows.resize(vertices, Follow::default());
        for (follow, (named, weights)) in follows.iter_mut().zip(named.iter().zip(&weights)) {
            for (joint, weight) in named.iter().zip(weights) {
                // Files fill the places they do not need with anything.
                if !(*weight > 0.0 && weight.is_finite()) {
                    continue;
                }
                if *joint as usize >= joints {
                    return Err(damaged());
                }
                follow.add(*joint as u32, *weight);
            }
        }
    }
    if follows.is_empty() {
        return Ok(None);
    }
    Ok(Some(follows.into_iter().map(Follow::evened).collect()))
}
