//! Characters: what loading makes of good and broken skins, and what poses do to pictures.

use lp_core::Movement;
use lp_core::movement::Act;
use lp_core::rig::{Bone, Move, Pose};

use super::load::corners;
use super::pictures::{difference, front, plain, taken};
use super::widget::{BACKGROUND, stage};
use super::{Glb, Shape, block, plain_ball};
use crate::load::parse;
use crate::math::{Vec3, vec3};
use crate::model::{Data, SKIN_VERTEX};
use crate::skeleton::tests::head;
use crate::{Camera, LoadError, Model, Shading, Side, View};

/// The next bone of a limb, if the bone is not its last.
fn next(bone: Bone) -> Option<Bone> {
    Bone::ALL.into_iter().find(|other| other.parent() == Some(bone))
}

/// A person made of blocks, one for every bone from where it begins to where the next one
/// does, and one for the skull. Returns the shape, and the bone of each of its vertices.
pub fn blocks(head: impl Fn(Bone) -> Vec3) -> (Shape, Vec<Bone>) {
    let mut shape = Shape::default();
    let mut bones = Vec::new();
    for bone in Bone::ALL {
        let (from, to) = match next(bone) {
            Some(next) => (head(bone), head(next)),
            None if bone == Bone::Head => (head(bone), head(bone) + vec3(0.0, 0.2, 0.0)),
            None => continue,
        };
        let size = (to - from).array().map(|length: f32| length.abs().max(0.08));
        let limb = block(size).moved(((from + to) * 0.5).array());
        bones.extend(vec![bone; limb.positions.len()]);
        shape = shape.with(&limb);
    }
    (shape, bones)
}

/// Every vertex follows one bone, which is the number `shift` further in the skin than in
/// `Bone::ALL`.
fn follows(bones: &[Bone], shift: u16) -> Vec<([u16; 4], [f32; 4])> {
    bones.iter().map(|bone| ([*bone as u16 + shift, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])).collect()
}

/// The person of [`blocks`] as a character with two levels.
pub fn person(head: impl Fn(Bone) -> Vec3 + Copy) -> Glb {
    let mut glb = Glb::default();
    let skin = glb.bones(head);
    let (shape, bones) = blocks(head);
    glb.skinned("person_LOD0", &shape, skin, &follows(&bones, 0));
    glb.skinned("person_LOD1", &shape, skin, &follows(&bones, 0));
    glb
}

/// The same shape without a skeleton.
fn statue() -> Model {
    let mut glb = Glb::default();
    let (shape, _) = blocks(head);
    glb.mesh("person_LOD0", &shape, None, "");
    glb.mesh("person_LOD1", &shape, None, "");
    glb.model()
}

/// The bones and weights of every corner of a level.
fn skin(data: &Data, level: usize) -> Vec<([u8; 4], [f32; 4])> {
    let corners = data.meshes[level].skin.chunks_exact(SKIN_VERTEX);
    corners
        .map(|corner| {
            let weight = |slot: usize| {
                let bytes = &corner[4 + slot * 4..][..4];
                f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            };
            ([corner[0], corner[1], corner[2], corner[3]], [0, 1, 2, 3].map(weight))
        })
        .collect()
}

fn refused(glb: &Glb) -> bool {
    matches!(parse(&glb.file()), Err(LoadError::Invalid(_)))
}

#[test]
fn a_character_has_a_skeleton_and_everything_else_stays_as_it_is() {
    let character = person(head).model();
    assert!(character.has_skeleton());
    let statue = statue();
    assert!(!statue.has_skeleton() && !plain_ball([0.5; 3], 0.0, 0.5).has_skeleton());
    // A model without a skeleton carries nothing for one.
    assert!(statue.0.meshes.iter().all(|mesh| mesh.skin.is_empty()));
    assert!(statue.0.skeleton.is_none());

    // The character is stored in rest, so it is the same shape at the same place.
    assert_eq!(character.levels(), statue.levels());
    assert_eq!(character.0.stands, statue.0.stands);
    for level in 0..2 {
        let (with, without) = (corners(&character.0, level), corners(&statue.0, level));
        assert_eq!(with.len(), without.len());
        for (with, without) in with.iter().zip(&without) {
            assert!((with.0 - without.0).length() < 1e-6 && (with.1 - without.1).length() < 1e-6);
            assert_eq!((with.2, with.3), (without.2, without.3));
        }
        // Every corner follows the bone of its block, and nothing else.
        let skin = skin(&character.0, level);
        assert_eq!(skin.len(), with.len());
        assert!(skin.iter().all(|(_, weights)| *weights == [1.0, 0.0, 0.0, 0.0]));
        let skull = skin.iter().filter(|(bones, _)| bones[0] == Bone::Head as u8).count();
        assert_eq!(skull, 36);
    }
}

#[test]
fn bones_and_weights_are_read_in_every_form_a_file_may_use() {
    let (shape, bones) = blocks(head);
    // Half on the own bone and a quarter on each of two others; the fourth place is unused
    // and holds a number that names no bone.
    let wanted: Vec<([u8; 4], [f32; 4])> =
        bones.iter().map(|bone| ([*bone as u8, 2, 5, 0], [0.5, 0.25, 0.25, 0.0])).collect();
    let forms: [(u32, bool, f32); 4] =
        [(5126, false, 1.0), (5121, true, 255.0), (5123, true, 65535.0), (5126, false, 3.0)];
    for wide in [false, true] {
        for (component, normalized, whole) in forms {
            let mut glb = Glb::default();
            let skin = glb.bones(head);
            let numbers = bones.iter().flat_map(|bone| [*bone as u16, 2, 5, 999]);
            let numbers: Vec<u8> = if wide {
                numbers.flat_map(u16::to_le_bytes).collect()
            } else {
                numbers.map(|number| number as u8).collect()
            };
            let named =
                glb.accessor(&numbers, if wide { 5123 } else { 5121 }, bones.len(), "VEC4", "");
            let shares = bones.iter().flat_map(|_| [0.5, 0.25, 0.25, 0.0]);
            // Weights that do not add up to one are brought there.
            let shares: Vec<u8> = match component {
                5121 => shares.map(|share| (share * whole).round() as u8).collect(),
                5123 => shares
                    .flat_map(|share| ((share * whole).round() as u16).to_le_bytes())
                    .collect(),
                _ => shares.flat_map(|share| (share * whole).to_le_bytes()).collect(),
            };
            let more = if normalized { r#","normalized":true"# } else { "" };
            let shares = glb.accessor(&shares, component, bones.len(), "VEC4", more);
            let attributes = format!(r#","JOINTS_0":{named},"WEIGHTS_0":{shares}"#);
            glb.skinned_by("person", &shape, skin, &attributes);
            let model = glb.model();
            assert!(model.has_skeleton());
            let read = skin_of_vertices(&model.0, &shape);
            for ((bones, weights), (wanted_bones, wanted_weights)) in read.iter().zip(&wanted) {
                // Without a weight it does not matter which bone is named.
                assert_eq!(bones[..3], wanted_bones[..3], "{component} {wide}");
                for (weight, wanted) in weights.iter().zip(wanted_weights) {
                    assert!((weight - wanted).abs() < 0.003, "{component} {wide}: {weights:?}");
                }
                assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-6);
            }
        }
    }
}

/// The skin of every vertex of the shape a model was made of, from the corners of its
/// triangles.
fn skin_of_vertices(data: &Data, shape: &Shape) -> Vec<([u8; 4], [f32; 4])> {
    let corners = skin(data, 0);
    let mut vertices = vec![([0; 4], [0.0; 4]); shape.positions.len()];
    for (corner, vertex) in corners.iter().zip(&shape.triangles) {
        vertices[*vertex as usize] = *corner;
    }
    vertices
}

#[test]
fn more_than_four_bones_leave_the_four_strongest() {
    let (shape, bones) = blocks(head);
    let mut glb = Glb::default();
    let skin = glb.bones(head);
    let count = bones.len();
    let set = |glb: &mut Glb, bones: [u16; 4], weights: [f32; 4]| {
        let named: Vec<u8> = (0..count).flat_map(|_| bones).flat_map(u16::to_le_bytes).collect();
        let named = glb.accessor(&named, 5123, count, "VEC4", "");
        (named, glb.vectors(&vec![weights; count]))
    };
    let first = set(&mut glb, [1, 2, 3, 4], [0.05, 0.3, 0.1, 0.05]);
    let second = set(&mut glb, [5, 6, 7, 8], [0.2, 0.0, 0.3, 0.0]);
    let attributes = format!(
        r#","JOINTS_0":{},"WEIGHTS_0":{},"JOINTS_1":{},"WEIGHTS_1":{}"#,
        first.0, first.1, second.0, second.1
    );
    glb.skinned_by("person", &shape, skin, &attributes);
    let (bones, weights) = skin_of(&glb.model())[0];
    let mut kept: Vec<(u8, f32)> = bones.into_iter().zip(weights).collect();
    kept.sort_by_key(|(bone, _)| *bone);
    let wanted = [(2, 0.3 / 0.9), (3, 0.1 / 0.9), (5, 0.2 / 0.9), (7, 0.3 / 0.9)];
    for ((bone, weight), (wanted_bone, wanted_weight)) in kept.iter().zip(wanted) {
        assert!(*bone == wanted_bone && (weight - wanted_weight).abs() < 1e-5, "{kept:?}");
    }
}

#[test]
fn a_skin_that_is_not_stored_in_rest_is_brought_there() {
    // The surface is stored five metres to the side, and every bone knows that. The node of
    // the mesh is somewhere else again, which means nothing for a mesh on a skin.
    let mut glb = Glb::default();
    let skin = glb.bones(head);
    let stored = Bone::ALL.map(|bone| crate::math::Mat4::moved(-head(bone) - vec3(5.0, 0.0, 0.0)));
    let inverse = glb.matrices(&stored.map(|matrix| matrix.array()));
    glb.skins[skin] = glb.skins[skin].replacen(
        r#""inverseBindMatrices":0"#,
        &format!(r#""inverseBindMatrices":{inverse}"#),
        1,
    );
    let (shape, bones) = blocks(head);
    glb.skinned("person_LOD0", &shape.clone().moved([5.0, 0.0, 0.0]), skin, &follows(&bones, 0));
    let last = glb.nodes.len() - 1;
    glb.nodes[last] =
        glb.nodes[last].replacen('{', r#"{"translation":[9,9,9],"scale":[2,2,2],"#, 1);
    let moved = glb.model();
    let rest = person(head).model();
    assert!(moved.has_skeleton());
    assert_eq!(moved.levels()[0], rest.levels()[0]);
    for (moved, rest) in corners(&moved.0, 0).iter().zip(&corners(&rest.0, 0)) {
        assert!((moved.0 - rest.0).length() < 1e-5, "{:?} {:?}", moved.0, rest.0);
    }

    // Without the matrices that say where the surface is stored, it is stored where it is.
    let mut glb = person(head);
    glb.skins[0] = glb.skins[0].replacen(r#""inverseBindMatrices":0,"#, "", 1);
    let plain = glb.model();
    assert!(plain.has_skeleton());
    // Every block then hangs at the place of its bone.
    let wanted = head(Bone::Head) + head(Bone::Head) + vec3(0.0, 0.2, 0.0);
    let highest = corners(&plain.0, 0).iter().map(|corner| corner.0.y).fold(0.0, f32::max);
    assert!((highest - wanted.y).abs() < 1e-5, "{highest}");
}

#[test]
fn what_follows_no_bone_stands_on_the_ground_with_the_character() {
    let mut glb = person(head);
    // A hat that is no part of the skin, and a part of the skin whose weights are all zero.
    glb.mesh("hat", &block([0.3, 0.1, 0.3]).moved([0.0, 1.9, 0.0]), None, "");
    let (shape, bones) = blocks(head);
    let nothing: Vec<([u16; 4], [f32; 4])> =
        bones.iter().map(|_| ([3, 3, 3, 3], [0.0; 4])).collect();
    glb.skinned("ghost", &shape.moved([0.0, 0.0, 1.0]), 0, &nothing);
    let last = glb.nodes.len() - 1;
    glb.nodes[last] = glb.nodes[last].replacen('{', r#"{"translation":[0,0,1],"#, 1);
    let model = glb.model();
    assert!(model.has_skeleton());
    let (places, skin) = (corners(&model.0, 0), skin(&model.0, 0));
    assert_eq!(places.len(), skin.len());
    let mut loose = 0;
    for (place, (bones, weights)) in places.iter().zip(&skin) {
        if place.0.y > 1.84 || place.0.z > 1.5 {
            assert_eq!((bones[0], *weights), (Bone::Root as u8, [1.0, 0.0, 0.0, 0.0]));
            loose += 1;
        }
    }
    // The parts without bones were placed by their nodes: the ghost two metres in front.
    assert_eq!(loose, 36 + bones.len() * 3 / 2);
}

#[test]
fn broken_skins_are_errors() {
    let (shape, bones) = blocks(head);
    let count = bones.len();
    let numbers = |values: [u16; 4]| -> Vec<u8> {
        (0..count).flat_map(|_| values).flat_map(u16::to_le_bytes).collect()
    };
    let weights = vec![[1.0, 0.0, 0.0, 0.0]; count];
    // Changes of the attributes of a mesh that hangs on a good skeleton.
    let attributes: [(&str, &dyn Fn(&mut Glb) -> (usize, usize)); 7] = [
        ("a bone that does not exist", &|glb| {
            (glb.accessor(&numbers([23, 0, 0, 0]), 5123, count, "VEC4", ""), glb.vectors(&weights))
        }),
        ("bones for fewer vertices", &|glb| {
            (
                glb.accessor(&numbers([1, 0, 0, 0]), 5123, count - 1, "VEC4", ""),
                glb.vectors(&weights),
            )
        }),
        ("weights for fewer vertices", &|glb| {
            let named = glb.accessor(&numbers([1, 0, 0, 0]), 5123, count, "VEC4", "");
            (named, glb.vectors(&weights[1..]))
        }),
        ("bones as fractions", &|glb| {
            let named: Vec<[f32; 4]> = vec![[1.0, 0.0, 0.0, 0.0]; count];
            (glb.vectors(&named), glb.vectors(&weights))
        }),
        ("three bones for each vertex", &|glb| {
            (glb.accessor(&numbers([1, 0, 0, 0]), 5123, count, "VEC3", ""), glb.vectors(&weights))
        }),
        ("weights as whole numbers", &|glb| {
            let named = glb.accessor(&numbers([1, 0, 0, 0]), 5123, count, "VEC4", "");
            (named, glb.accessor(&vec![1; count * 4], 5121, count, "VEC4", ""))
        }),
        ("bones behind the end of the file", &|glb| {
            (
                glb.accessor(&numbers([1, 0, 0, 0]), 5123, count + 1000, "VEC4", ""),
                glb.vectors(&weights),
            )
        }),
    ];
    for (what, change) in attributes {
        let mut glb = Glb::default();
        let skin = glb.bones(head);
        let (named, shares) = change(&mut glb);
        let attributes = format!(r#","JOINTS_0":{named},"WEIGHTS_0":{shares}"#);
        glb.skinned_by("person", &shape, skin, &attributes);
        assert!(refused(&glb), "{what}");
    }

    // Changes of the skin itself.
    let skins: [(&str, &dyn Fn(&mut Glb)); 6] = [
        ("fewer matrices than bones", &|glb| {
            let short = glb.matrices(&[crate::math::Mat4::IDENTITY.array(); 22]);
            glb.skins[0] = glb.skins[0].replacen(":0,", &format!(":{short},"), 1);
        }),
        ("matrices that are vectors", &|glb| {
            let vectors = glb.vectors(&[[0.0_f32; 4]; 23]);
            glb.skins[0] = glb.skins[0].replacen(":0,", &format!(":{vectors},"), 1);
        }),
        ("a matrix that is no number", &|glb| {
            let mut matrices = [crate::math::Mat4::IDENTITY.array(); 23];
            matrices[7][12] = f32::NAN;
            let broken = glb.matrices(&matrices);
            glb.skins[0] = glb.skins[0].replacen(":0,", &format!(":{broken},"), 1);
        }),
        ("matrices that do not exist", &|glb| {
            glb.skins[0] = glb.skins[0].replacen(":0,", ":4000,", 1);
        }),
        ("a bone that is no node", &|glb| {
            glb.skins[0] = glb.skins[0].replacen("[0,", "[4000,", 1);
        }),
        ("a skin that does not exist", &|glb| {
            let last = glb.nodes.len() - 1;
            glb.nodes[last] = glb.nodes[last].replacen(r#""skin":0"#, r#""skin":7"#, 1);
        }),
    ];
    for (what, change) in skins {
        let mut glb = person(head);
        assert!(!refused(&glb));
        change(&mut glb);
        assert!(refused(&glb), "{what}");
    }
}

#[test]
fn skins_that_are_no_characters_are_shown_without_a_skeleton() {
    let rest = person(head).model();
    let same_shape = |model: &Model| {
        assert!(!model.has_skeleton());
        assert!(model.0.meshes.iter().all(|mesh| mesh.skin.is_empty()));
        assert_eq!(model.levels(), rest.levels());
    };

    // A bone has another name.
    let mut glb = person(head);
    glb.nodes[9] = glb.nodes[9].replacen("LeftLowerArm", "mixamorig:LeftForeArm", 1);
    same_shape(&glb.model());

    // More bones than the table of the graphics card holds. The surface is still held by
    // those it names.
    let mut glb = person(head);
    let extra: Vec<String> = (0..300).map(|_| "0".to_owned()).collect();
    glb.skins[0] = glb.skins[0].replacen("]}", &format!(",{}]}}", extra.join(",")), 1);
    let many = glb.accessor(&[0; 323 * 64], 5126, 323, "MAT4", "");
    let identity = crate::math::Mat4::IDENTITY.array();
    let start = glb.data.len() - 323 * 64;
    for (index, bone) in Bone::ALL.into_iter().enumerate() {
        let matrix = crate::math::Mat4::moved(-head(bone)).array();
        let bytes: Vec<u8> = matrix.iter().flat_map(|number| number.to_le_bytes()).collect();
        glb.data[start + index * 64..][..64].copy_from_slice(&bytes);
    }
    for index in 23..323 {
        let bytes: Vec<u8> = identity.iter().flat_map(|number| number.to_le_bytes()).collect();
        glb.data[start + index * 64..][..64].copy_from_slice(&bytes);
    }
    glb.skins[0] = glb.skins[0].replacen(":0,", &format!(":{many},"), 1);
    same_shape(&glb.model());

    // The bones are not part of the scene: there is nowhere they could be, and the mesh is
    // shown as it is stored.
    let mut glb = person(head);
    let meshes = format!("{},{}", glb.nodes.len() - 2, glb.nodes.len() - 1);
    glb.extra = format!(r#""scenes":[{{"nodes":[{meshes}]}}],"scene":0,"#);
    same_shape(&glb.model());

    // Bones without weights, and weights without bones, are no skin.
    let (shape, bones) = blocks(head);
    for attribute in ["JOINTS_0", "WEIGHTS_0"] {
        let mut glb = Glb::default();
        let skin = glb.bones(head);
        let weights = glb.vectors(&vec![[1.0_f32, 0.0, 0.0, 0.0]; bones.len()]);
        glb.skinned_by("person_LOD0", &shape, skin, &format!(r#","{attribute}":{weights}"#));
        glb.skinned_by("person_LOD1", &shape, skin, "");
        let model = glb.model();
        // The skeleton is there, but nothing hangs on it: all of it follows the root.
        assert!(model.has_skeleton());
        assert!(skin_of(&model).iter().all(|(bones, _)| bones[0] == Bone::Root as u8));
    }
}

fn skin_of(model: &Model) -> Vec<([u8; 4], [f32; 4])> {
    skin(&model.0, 0)
}

#[test]
fn bones_tied_into_a_knot_do_not_hang() {
    // The hand carries the hips.
    let mut glb = person(head);
    glb.nodes[10] = glb.nodes[10].replacen('}', r#","children":[1]}"#, 1);
    let model = glb.model();
    assert!(model.has_skeleton());
    assert_eq!(model.levels()[0].triangles, blocks(head).0.triangles.len() / 3);
    // The root carries itself, so no node of the skeleton is left to begin the scene with.
    let mut glb = person(head);
    glb.nodes[0] = glb.nodes[0].replacen("[1]", "[1,0]", 1);
    assert!(!glb.model().has_skeleton());
}

fn posed(act: impl Into<Act>) -> View {
    View { act: act.into(), ..plain(Shading::Colour) }
}

fn walk() -> Act {
    Movement::find("walk").unwrap().into()
}

/// Left, top, right and bottom of what a picture shows.
fn extent(picture: &image::RgbaImage) -> [u32; 4] {
    let shown = picture.enumerate_pixels().filter(|(_, _, pixel)| pixel.0[3] > 0);
    shown.fold([u32::MAX, u32::MAX, 0, 0], |[left, top, right, bottom], (x, y, _)| {
        [left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)]
    })
}

#[test]
fn in_rest_a_character_looks_like_the_same_model_without_bones() {
    let (character, statue) = (person(head).model(), statue());
    for shading in [Shading::Lit, Shading::Clay, Shading::Normals] {
        let view = View { shading, wireframe: true, ..View::default() };
        let Some(with) = taken(&character, Camera::default(), view) else { return };
        let without = taken(&statue, Camera::default(), view).unwrap();
        assert_eq!(with, without, "{shading:?}");
    }
    // A model without a skeleton ignores poses.
    let Some(rest) = taken(&statue, front(), posed(Pose::Rest)) else { return };
    assert_eq!(taken(&statue, front(), View { time: 3.0, ..posed(walk()) }).unwrap(), rest);
}

#[test]
fn a_pose_moves_the_surface_in_every_view() {
    let character = person(head).model();
    // From a little further away, so that raised arms stay in the picture: 94 pixels are
    // a metre.
    let front = front().zoomed(-2.0);
    let Some(rest) = taken(&character, front, posed(Pose::Rest)) else { return };
    let down = taken(&character, front, posed(Pose::ArmsDown)).unwrap();
    let up = taken(&character, front, posed(Pose::ArmsUp)).unwrap();
    // The arms reach 0.75 to each side in rest; hanging, they stay near the body.
    let ([left, top, right, bottom], [down_left, down_top, down_right, down_bottom], raised) =
        (extent(&rest), extent(&down), extent(&up));
    assert!(right - left > 130 && down_right - down_left < 90, "{:?}", extent(&down));
    assert!(down_left > left + 30 && down_right + 30 < right);
    assert!(raised[1] + 12 < top && raised[1] > 0, "{raised:?}");
    // The feet stay where they are, and so does the camera: the legs are the same pixels.
    assert_eq!((down_top, down_bottom), (top, bottom));
    assert_eq!(raised[3], bottom);
    let legs = |picture: &image::RgbaImage| {
        image::imageops::crop_imm(picture, 0, 150, 256, 106).to_image()
    };
    assert_eq!(legs(&down), legs(&rest));
    assert_eq!(legs(&up), legs(&rest));

    // The same outline in every shading, with the wireframe, and in the other level.
    let outline = |picture: &image::RgbaImage| -> Vec<bool> {
        picture.pixels().map(|pixel| pixel.0[3] > 200).collect()
    };
    let wanted = outline(&up);
    for shading in [Shading::Clay, Shading::Normals, Shading::Roughness, Shading::Metallic] {
        let view = View { shading, wireframe: true, level: 1, ..posed(Pose::ArmsUp) };
        let other = taken(&character, front, view).unwrap();
        let wrong = outline(&other).iter().zip(&wanted).filter(|(a, b)| a != b).count();
        assert!(wrong < 30, "{shading:?}: {wrong}");
    }
    // The flat view shows the texture, which no pose moves.
    let flat = |pose: Pose| taken(&character, front, View { shading: Shading::Uv, ..posed(pose) });
    assert_eq!(flat(Pose::ArmsUp), flat(Pose::Rest));
}

#[test]
fn the_shadow_follows_the_pose() {
    let character = person(head).model();
    let above = Camera::default().looking_from(Side::Top).zoomed(-6.0);
    let lit = |pose: Pose| View { act: pose.into(), grid: false, ..View::default() };
    let Some(rest) = taken(&character, above, lit(Pose::Rest)) else { return };
    let up = taken(&character, above, lit(Pose::ArmsUp)).unwrap();
    // How dark the ground is where the middle of the left forearm throws its shadow.
    let towards_light = vec3(-0.50, 0.62, 0.60);
    let shadow_of_forearm = |pose: Pose, picture: &image::RgbaImage| {
        let posed = character.0.skeleton.as_ref().unwrap().act(pose.into(), 0.0);
        let at = |bone: Bone| posed.from_rest[bone as usize].point(head(bone));
        let forearm = (at(Bone::LeftLowerArm) + at(Bone::LeftHand)) * 0.5;
        let ground = forearm - towards_light * (forearm.y / towards_light.y);
        let size = iced::Size::new(256.0, 256.0);
        let seen = above.on_screen(&character, 0, ground.array(), size).unwrap();
        picture.get_pixel(seen.x.round() as u32, seen.y.round() as u32).0[3]
    };
    assert!(shadow_of_forearm(Pose::Rest, &rest) > 60);
    assert_eq!(shadow_of_forearm(Pose::Rest, &up), 0);
    // Raised arms reach out of the ball around the model in rest. Their shadow is still there.
    assert!(shadow_of_forearm(Pose::ArmsUp, &up) > 60);
    assert_eq!(shadow_of_forearm(Pose::ArmsUp, &rest), 0);
}

#[test]
fn a_walk_goes_on_with_the_time_and_poses_stand_still() {
    let character = person(head).model();
    let side = Camera::default().looking_from(Side::Left);
    let at = |act: Act, time: f32| taken(&character, side, View { time, ..posed(act) });
    let Some(start) = at(walk(), 0.0) else { return };
    let later = at(walk(), 0.3).unwrap();
    assert!(difference(&start, &later) > 0.5, "{}", difference(&start, &later));
    // After a whole step everything is where it was.
    assert!(
        difference(&start, &at(walk(), Movement::find("walk").unwrap().seconds).unwrap()) < 0.02
    );
    assert_eq!(at(Pose::Kick.into(), 0.0), at(Pose::Kick.into(), 0.3));
    // No time at all is the beginning.
    assert_eq!(at(walk(), f32::NAN).unwrap(), start);
}

#[test]
fn a_viewer_in_a_window_shows_the_pose_that_a_picture_shows() {
    let Some(mut stage) = stage("wgpu", (256.0, 256.0), 1.0) else { return };
    let character = person(head).model();
    let camera = front().zoomed(-2.0);
    for act in [Pose::Rest.into(), Pose::ArmsUp.into(), walk()] {
        let page =
            || -> iced::Element<'_, ()> { crate::viewport(&character, camera, posed(act), |_| ()) };
        let window = stage.settled(page);
        let picture = taken(&character, camera, posed(act)).unwrap();
        let differs = |(window, picture): (&image::Rgba<u8>, &image::Rgba<u8>)| {
            (window.0[..3] != BACKGROUND) != (picture.0[3] > 0)
        };
        let wrong = window.pixels().zip(picture.pixels()).filter(|pixels| differs(*pixels)).count();
        // Some pixels at slanted edges; a pose moves thousands.
        assert!(wrong < 100, "{act:?}: {wrong} pixels");
    }
}

/// Where the bones of a person begin whose arms hang the way `Pose::ArmsDown` wants them.
fn hanging(bone: Bone) -> Vec3 {
    let towards = |bone: Bone| {
        let moves = Pose::ArmsDown.moves();
        let Some((_, Move::Point(towards))) = moves.into_iter().find(|(moved, _)| *moved == bone)
        else {
            panic!("the pose should say where {bone:?} points");
        };
        Vec3::from(towards).direction().unwrap()
    };
    let [upper, lower, hand] = if (bone as usize) < Bone::RightShoulder as usize {
        [Bone::LeftUpperArm, Bone::LeftLowerArm, Bone::LeftHand]
    } else {
        [Bone::RightUpperArm, Bone::RightLowerArm, Bone::RightHand]
    };
    let elbow = head(upper) + towards(upper) * 0.3;
    match bone {
        bone if bone == lower => elbow,
        bone if bone == hand => elbow + towards(lower) * 0.25,
        other => head(other),
    }
}

#[test]
fn a_pose_that_changes_nothing_shows_the_model_in_rest() {
    // The arms hang already. The pose still goes all the way through the bones on the
    // graphics card, and must come out where it went in.
    let mut glb = Glb::default();
    let skin = glb.bones(hanging);
    // A shape whose blocks do not depend on the directions of the bones.
    let (shape, bones) = blocks(head);
    glb.skinned("person", &shape, skin, &follows(&bones, 0));
    let character = glb.model();
    for (camera, shading) in [(front(), Shading::Colour), (Camera::default(), Shading::Lit)] {
        let view = |pose: Pose| View { act: pose.into(), shading, ..View::default() };
        let Some(rest) = taken(&character, camera, view(Pose::Rest)) else { return };
        let down = taken(&character, camera, view(Pose::ArmsDown)).unwrap();
        // The arms alone, stretched out, are a hundred times as much.
        assert!(difference(&rest, &down) < 0.05, "{}", difference(&rest, &down));
    }
}

/// Not a check: writes pictures of the person of blocks in every pose into the folder that
/// `LP_SHOW` names, to look at.
#[test]
#[ignore = "pictures to look at, made by hand"]
fn show_the_person_of_blocks() {
    let Some(folder) = std::env::var_os("LP_SHOW") else { return };
    let character = person(head).model();
    for pose in Pose::ALL {
        let view = View { act: pose.into(), ..View::default() };
        let camera = Camera::default().zoomed(-2.0);
        let picture = crate::picture(&character, camera, view, (480, 480)).unwrap();
        picture.save(std::path::Path::new(&folder).join(format!("blocks_{pose:?}.png"))).unwrap();
        let view = posed(pose);
        let picture = taken(&character, front().zoomed(-2.0), view).unwrap();
        picture.save(std::path::Path::new(&folder).join(format!("front_{pose:?}.png"))).unwrap();
    }
}
