//! What loading makes of good, incomplete, damaged and hostile files.

use std::path::Path;

use image::ImageFormat;

use super::{Glb, Shape, ball, block, filled, glb, model, triangle_glb, wall};
use crate::load::parse;
use crate::math::{Vec3, vec3};
use crate::model::{Data, MESH_VERTEX};
use crate::{LoadError, Model};

/// Position, normal, tangent with its sign, and texture coordinates of every corner.
pub fn corners(data: &Data, level: usize) -> Vec<(Vec3, Vec3, [f32; 4], [f32; 2])> {
    let corners = data.meshes[level].vertices.chunks_exact(MESH_VERTEX);
    corners
        .map(|corner| {
            let numbers: Vec<f32> = corner
                .chunks_exact(4)
                .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                .collect();
            let n = |at: usize| numbers[at];
            (
                vec3(n(0), n(1), n(2)),
                vec3(n(3), n(4), n(5)),
                [n(6), n(7), n(8), n(9)],
                [n(10), n(11)],
            )
        })
        .collect()
}

fn reason(file: &[u8]) -> String {
    match parse(file) {
        Err(LoadError::Invalid(reason)) => reason,
        Err(other) => panic!("unexpected kind of error: {other}"),
        Ok(_) => panic!("the file should not load"),
    }
}

#[test]
fn a_file_without_names_is_one_level() {
    let model = model(&triangle_glb());
    assert_eq!(model.levels().len(), 1);
    let level = &model.levels()[0];
    assert_eq!((level.triangles, level.vertices, level.size), (1, 3, [1.0, 0.0, 1.0]));
    assert_eq!(model.collision_shapes(), 0);
    assert_eq!(model.texture_size(), None);
    assert_eq!(model.0.stands[0].ground, 0.0);
}

#[test]
fn levels_and_collision_shapes_are_found_by_their_names() {
    let mut glb = Glb::default();
    // Not in order, and one with the name on the node instead of the mesh.
    glb.mesh("lamp_LOD1", &ball(8), None, "");
    glb.mesh("lamp_COL_01", &block([0.5, 1.0, 1.0]).moved([0.25, 0.0, 0.0]), None, "");
    glb.mesh("lamp_LOD0", &ball(16), None, "");
    glb.mesh("Mesh.004", &ball(4), None, r#""name":"lamp_LOD2","#);
    glb.mesh("lamp_COL_00", &block([0.5, 1.0, 1.0]).moved([-0.25, 0.0, 0.0]), None, "");
    let model = glb.model();

    let triangles: Vec<usize> = model.levels().iter().map(|level| level.triangles).collect();
    assert_eq!(triangles, [16 * 16 * 4, 8 * 8 * 4, 4 * 4 * 4]);
    let vertices: Vec<usize> = model.levels().iter().map(|level| level.vertices).collect();
    assert_eq!(vertices, [17 * 33, 9 * 17, 5 * 9]);
    for level in model.levels() {
        assert!(level.size.iter().all(|side| (side - 1.0).abs() < 1e-5), "{level:?}");
    }
    assert_eq!(model.collision_shapes(), 2);
    // Twelve triangles each, and the first shape is the one with the lower number.
    assert_eq!(model.0.hulls.vertices.len(), 2 * 12 * 3 * crate::model::HULL_VERTEX);
    let first = f32::from_le_bytes(model.0.hulls.vertices[..4].try_into().unwrap());
    assert!(first < 0.0, "{first}");
    // The camera fits the collision shapes as well, whose corners reach past the ball.
    let reach = vec3(0.5, 0.5, 0.5).length();
    assert!(
        (model.0.stands[0].subject.radius - reach).abs() < 1e-4
            && model.0.stands[0].subject.centre.length() < 1e-4
    );
}

#[test]
fn parts_without_a_level_belong_to_every_level() {
    let mut glb = Glb::default();
    glb.mesh("lamp_LOD0", &ball(8), None, "");
    glb.mesh("lamp_LOD1", &ball(4), None, "");
    glb.mesh("handle", &block([0.1, 0.1, 0.1]).moved([0.0, 0.6, 0.0]), None, "");
    let model = glb.model();
    let triangles: Vec<usize> = model.levels().iter().map(|level| level.triangles).collect();
    assert_eq!(triangles, [8 * 8 * 4 + 12, 4 * 4 * 4 + 12]);
    assert!((model.levels()[1].size[1] - 1.15).abs() < 1e-5);
}

#[test]
fn nodes_place_their_meshes() {
    let mut glb = Glb::default();
    glb.mesh("part", &block([1.0, 1.0, 1.0]), None, "");
    // The node with the mesh is the child of one that doubles and moves it. The parent is
    // turned a quarter around the upright axis: what was right now points to the back.
    glb.nodes[0] = r#"{"mesh":0,"translation":[1,0,0],"scale":[1,3,1]}"#.into();
    glb.nodes.push(
        r#"{"children":[0],"scale":[2,2,2],"translation":[0,10,0],"rotation":[0,0.70710678,0,0.70710678]}"#.into(),
    );
    let model = glb.model();
    let level = &model.levels()[0];
    assert!(
        level.size.iter().zip([2.0, 6.0, 2.0]).all(|(side, wanted)| (side - wanted).abs() < 1e-4)
    );
    let centre = model.0.stands[0].subject.centre;
    assert!((centre - vec3(0.0, 10.0, -2.0)).length() < 1e-4, "{centre:?}");
    assert!((model.0.stands[0].ground - 7.0).abs() < 1e-4);
    for (position, normal, _, _) in corners(&model.0, 0) {
        assert!((normal.length() - 1.0).abs() < 1e-4);
        assert!(normal.dot(position - centre) > 0.0, "a normal points inwards");
    }
}

#[test]
fn a_mirrored_part_keeps_its_outside_outside() {
    let mut glb = Glb::default();
    glb.mesh("part", &ball(8), None, r#""scale":[-1,1,1],"#);
    let model = glb.model();
    for corner in corners(&model.0, 0).chunks_exact(3) {
        let [a, b, c] = [corner[0].0, corner[1].0, corner[2].0];
        let facing = (b - a).cross(c - a);
        if facing.length() > 1e-6 {
            assert!(facing.dot(a + b + c) > 0.0, "a triangle is inside out");
            assert!(corner[0].1.dot(a) > 0.0, "a normal points inwards");
        }
    }
}

#[test]
fn the_file_says_whether_the_inside_is_shown() {
    for (material, both_sides) in [(Some(0), false), (Some(1), true), (None, true)] {
        let mut glb = Glb::default();
        glb.material([1.0; 3], 0.0, 0.5);
        glb.materials.push(r#"{"doubleSided":true}"#.into());
        glb.mesh("part", &wall(), material, "");
        assert_eq!(glb.model().0.materials[0].both_sides, both_sides, "{material:?}");
    }
}

#[test]
fn missing_normals_and_tangents_are_computed() {
    let mut glb = Glb::default();
    let relief = glb.texture(&filled(4, 4, [128, 128, 255]), ImageFormat::Png);
    glb.materials.push(format!(r#"{{"normalTexture":{{"index":{relief}}}}}"#));
    glb.mesh("ball", &ball(16).without_normals(), Some(0), "");
    let model = glb.model();
    // The corners at the poles belong to triangles without an area, which are never seen.
    let seen = corners(&model.0, 0).into_iter().filter(|corner| corner.0.y.abs() < 0.49);
    for (position, normal, [x, y, z, sign], _) in seen {
        let outward = position.direction().unwrap();
        assert!(normal.dot(outward) > 0.97, "{normal:?} at {position:?}");
        let tangent = vec3(x, y, z);
        assert!((tangent.length() - 1.0).abs() < 1e-3 && tangent.dot(normal).abs() < 1e-3);
        assert_eq!(sign, 1.0);
        // Away from the poles the texture runs around the ball, towards the right as
        // seen from outside.
        if position.y.abs() < 0.4 {
            let around = Vec3::UP.cross(outward).direction().unwrap();
            assert!(tangent.dot(around) > 0.9, "{tangent:?} at {position:?}");
        }
    }
}

#[test]
fn without_texture_coordinates_there_is_no_tangent() {
    let mut glb = Glb::default();
    glb.mesh("ball", &ball(4).without_uvs(), None, "");
    let model = glb.model();
    assert!(
        corners(&model.0, 0)
            .iter()
            .all(|(_, _, tangent, uv)| *tangent == [0.0; 4] && *uv == [0.0; 2])
    );
}

#[test]
fn strips_and_fans_are_triangles_too() {
    let square = wall();
    for (mode, order, facing) in [(5, [0, 3, 1, 2], 2), (6, [0, 3, 2, 1], 2)] {
        let mut glb = Glb::default();
        glb.mesh("wall", &Shape { triangles: order.to_vec(), ..square.clone() }, None, "");
        glb.meshes[0] =
            glb.meshes[0].replace(r#""indices""#, &format!(r#""mode":{mode},"indices""#));
        let model = glb.model();
        assert_eq!(model.levels()[0].triangles, facing);
        for corner in corners(&model.0, 0).chunks_exact(3) {
            let turn = (corner[1].0 - corner[0].0).cross(corner[2].0 - corner[0].0);
            assert!(turn.z > 0.0, "mode {mode}: a triangle faces away");
        }
    }
    // Points and lines are no surface.
    let mut glb = Glb::default();
    glb.mesh("wall", &square, None, "");
    glb.meshes[0] = glb.meshes[0].replace(r#""indices""#, r#""mode":1,"indices""#);
    assert_eq!(reason(&glb.file()), "it contains no triangles");
}

#[test]
fn textures_are_decoded_once_and_shared_by_all_levels() {
    let mut glb = Glb::default();
    let colour = glb.texture(&filled(64, 32, [200, 100, 50]), ImageFormat::Png);
    let surface = glb.texture(&filled(16, 16, [255, 128, 0]), ImageFormat::Jpeg);
    let relief = glb.texture(&filled(8, 8, [128, 128, 255]), ImageFormat::WebP);
    glb.materials.push(format!(
        r#"{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":{colour}}},
            "metallicRoughnessTexture":{{"index":{surface}}}}},
            "occlusionTexture":{{"index":{surface}}},"normalTexture":{{"index":{relief},"scale":0.5}}}}"#
    ));
    glb.mesh("x_LOD0", &ball(8), Some(0), "");
    glb.mesh("x_LOD1", &ball(4), Some(0), "");
    let model = glb.model();
    assert_eq!(model.0.textures.len(), 3);
    assert_eq!(model.texture_size(), Some((64, 32)));
    assert_eq!(model.0.materials.len(), 1);
    let material = &model.0.materials[0];
    assert_eq!(material.maps.surface, material.maps.occlusion);
    assert_eq!(material.relief, 0.5);
    let texture = |index: Option<usize>| &model.0.textures[index.unwrap()];
    assert!(texture(material.maps.colour).colour && !texture(material.maps.normal).colour);
    assert_eq!(texture(material.maps.colour).pixels.get_pixel(3, 3).0, [200, 100, 50, 255]);
    assert_eq!(texture(material.maps.normal).pixels.get_pixel(3, 3).0, [128, 128, 255, 255]);
    assert!(model.0.meshes.iter().all(|mesh| mesh.parts.len() == 1 && mesh.parts[0].material == 0));
}

#[test]
fn a_picture_used_as_colour_and_as_measurement_is_kept_in_both_ways() {
    let mut glb = Glb::default();
    let both = glb.texture(&filled(4, 4, [200, 100, 50]), ImageFormat::Png);
    glb.materials.push(format!(
        r#"{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":{both}}},
            "metallicRoughnessTexture":{{"index":{both}}}}}}}"#
    ));
    glb.mesh("ball", &ball(4), Some(0), "");
    let model = glb.model();
    assert_eq!(
        model.0.textures.iter().map(|texture| texture.colour).collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn webp_textures_of_the_extension_are_read() {
    let mut glb = Glb::default();
    glb.texture(&filled(8, 4, [10, 200, 30]), ImageFormat::WebP);
    glb.textures[0] = r#"{"extensions":{"EXT_texture_webp":{"source":0}}}"#.into();
    glb.extra =
        r#""extensionsUsed":["EXT_texture_webp"],"extensionsRequired":["EXT_texture_webp"],"#
            .into();
    glb.materials.push(r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}"#.into());
    glb.mesh("ball", &ball(4), Some(0), "");
    assert_eq!(glb.model().texture_size(), Some((8, 4)));

    glb.textures[0] = r#"{"extensions":{"EXT_texture_webp":{"source":7}}}"#.into();
    assert_eq!(reason(&glb.file()), "it is damaged");
}

#[test]
fn what_cannot_be_shown_is_named() {
    let mut glb = Glb::default();
    glb.mesh("ball", &ball(4), None, "");
    glb.extra = r#""extensionsRequired":["KHR_draco_mesh_compression"],"#.into();
    assert_eq!(
        reason(&glb.file()),
        "it needs something that is not supported (KHR_draco_mesh_compression)"
    );

    let json = r#"{"asset":{"version":"2.0"},"nodes":[{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,1]}],
        "bufferViews":[{"buffer":0,"byteLength":36}],"buffers":[{"byteLength":36,"uri":"shape.bin"}]}"#;
    assert!(reason(json.as_bytes()).starts_with("it keeps its data in other files"));

    let mut glb = Glb::default();
    glb.mesh("ball", &ball(4), None, "");
    let sparse = r#""sparse":{"count":1,"indices":{"bufferView":0,"componentType":5125},"values":{"bufferView":0}},"type""#;
    glb.accessors[0] = glb.accessors[0].replace(r#""type""#, sparse);
    assert!(reason(&glb.file()).contains("sparse"));

    let mut glb = Glb::default();
    glb.images.push(r#"{"uri":"wood.png"}"#.into());
    glb.textures.push(r#"{"source":0}"#.into());
    glb.materials.push(r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}"#.into());
    glb.mesh("ball", &ball(4), Some(0), "");
    assert!(reason(&glb.file()).starts_with("it keeps its textures in other files"));
}

#[test]
fn files_that_are_no_models_are_refused() {
    for file in [&b""[..], b"glTF", b"not a model at all", b"{}", b"[1, 2, 3]", &[0xff; 64]] {
        assert_eq!(reason(file), "it is damaged or not a GLB file");
    }
    assert_eq!(reason(&glb(r#"{"asset":{"version":"2.0"}}"#, &[])), "it contains no triangles");
    // A part that is cut off anywhere is no model either, and nothing breaks finding out.
    let mut whole = Glb::default();
    let colour = whole.texture(&filled(8, 8, [200, 100, 50]), ImageFormat::Png);
    whole
        .materials
        .push(format!(r#"{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":{colour}}}}}}}"#));
    whole.mesh("ball", &ball(4), Some(0), "");
    let whole = whole.file();
    for length in (0..whole.len()).step_by(7) {
        assert!(parse(&whole[..length]).is_err(), "cut off after {length} bytes");
    }
}

#[test]
fn wrong_numbers_in_a_file_are_errors() {
    let wrong = |change: &dyn Fn(&mut Glb)| {
        let mut glb = Glb::default();
        glb.mesh("ball", &ball(4), None, "");
        change(&mut glb);
        reason(&glb.file())
    };
    // A corner that is not there.
    assert_eq!(
        wrong(&|glb| glb.data.last_chunk_mut().unwrap().clone_from(&9999u32.to_le_bytes())),
        "it is damaged"
    );
    // More numbers than the file holds, in every place where a file can claim that.
    for (old, new) in [
        (r#""count":45"#, r#""count":46"#),
        (r#""count":45"#, r#""count":100000"#),
        (r#""count":45"#, r#""byteOffset":4294967295,"count":45"#),
        (r#""count":45"#, r#""byteOffset":8,"count":45"#),
    ] {
        assert_eq!(
            wrong(&|glb| glb.accessors[0] = glb.accessors[0].replace(old, new)),
            "it is damaged",
            "{new}"
        );
    }
    for count in ["4000000000", "18446744073709551615"] {
        let claimed = format!(r#""count":{count}"#);
        let reason =
            wrong(&|glb| glb.accessors[0] = glb.accessors[0].replace(r#""count":45"#, &claimed));
        assert_eq!(reason, "it has more than one and a half million triangles");
    }
    for (old, new) in [
        (r#""byteLength":540"#, r#""byteLength":99999999"#),
        (r#""byteOffset":0"#, r#""byteOffset":4294967000"#),
        (r#""byteOffset":0"#, r#""byteOffset":18446744073709551000"#),
        // Elements that overlap.
        (r#""byteLength":540"#, r#""byteLength":540,"byteStride":4"#),
    ] {
        let reason = wrong(&|glb| glb.views[0] = glb.views[0].replace(old, new));
        assert!(reason.starts_with("it is damaged"), "{new}: {reason}");
    }
    // The wrong kind of numbers.
    assert_eq!(
        wrong(&|glb| glb.accessors[0] = glb.accessors[0].replace("VEC3", "VEC2")),
        "it is damaged"
    );
    assert_eq!(
        wrong(&|glb| glb.accessors[3] = glb.accessors[3].replace("5125", "5126")),
        "it is damaged"
    );
    assert!(
        wrong(&|glb| glb.accessors[0] = glb.accessors[0].replace("5126", "77"))
            .starts_with("it is damaged")
    );
    // Normals for other vertices than there are.
    assert_eq!(
        wrong(&|glb| glb.accessors[1] = glb.accessors[1].replace(r#""count":45"#, r#""count":44"#)),
        "it is damaged"
    );
    // Positions that are no numbers, or nowhere.
    assert_eq!(
        wrong(&|glb| glb.data[..4].copy_from_slice(&f32::NAN.to_le_bytes())),
        "it is damaged"
    );
    assert_eq!(
        wrong(&|glb| glb.data[4..8].copy_from_slice(&f32::INFINITY.to_le_bytes())),
        "it is damaged"
    );
    assert_eq!(
        wrong(&|glb| {
            glb.nodes[0] = r#"{"mesh":0,"translation":[3e38,0,0]}"#.into();
            glb.nodes.push(r#"{"children":[0],"translation":[3e38,0,0]}"#.into());
        }),
        "it is damaged"
    );
    assert_eq!(
        wrong(&|glb| glb.nodes[0] = r#"{"mesh":0,"scale":[1,0,1]}"#.into()),
        "a part of it has no size"
    );
    assert_eq!(
        wrong(&|glb| glb.nodes[0] = r#"{"mesh":0,"scale":[0,0,0]}"#.into()),
        "a part of it has no size"
    );
    assert!(wrong(&|glb| glb.nodes[0] = r#"{"mesh":5}"#.into()).starts_with("it is damaged"));
    assert!(
        wrong(&|glb| glb.meshes[0] = glb.meshes[0].replace(r#""POSITION":0"#, r#""POSITION":50"#))
            .starts_with("it is damaged")
    );
}

#[test]
fn a_model_without_a_size_is_refused() {
    let mut glb = Glb::default();
    let point =
        Shape { positions: vec![[1.0, 2.0, 3.0]; 3], triangles: vec![0, 1, 2], ..Shape::default() };
    glb.mesh("point", &point, None, "");
    assert_eq!(reason(&glb.file()), "it has no size");
}

#[test]
fn too_many_triangles_are_refused_before_they_are_read() {
    let mut glb = Glb::default();
    glb.mesh("ball", &ball(4), None, "");
    // The same corners again and again: a small file that asks for a lot of memory.
    let corners = 3 * 1_500_001;
    let view = glb.view(&vec![0; corners * 4]);
    glb.accessors[3] = format!(
        r#"{{"bufferView":{view},"componentType":5125,"count":{corners},"type":"SCALAR"}}"#
    );
    assert_eq!(reason(&glb.file()), "it has more than one and a half million triangles");

    // Many nodes that show the same mesh add up as well.
    let mut glb = Glb::default();
    glb.mesh("ball", &ball(64), None, "");
    glb.nodes = vec![r#"{"mesh":0}"#.to_string(); 100];
    assert_eq!(reason(&glb.file()), "it has more than one and a half million triangles");
}

#[test]
fn nodes_tied_into_a_knot_do_not_hang() {
    let mut glb = Glb::default();
    glb.mesh("ball", &ball(4), None, "");
    glb.nodes = vec![
        r#"{"mesh":0,"children":[1]}"#.into(),
        r#"{"mesh":0,"children":[0,1,2],"translation":[2,0,0]}"#.into(),
        r#"{"children":[2,0]}"#.into(),
    ];
    // No node is a root here, so nothing is shown.
    assert_eq!(reason(&glb.file()), "it contains no triangles");
    // With a scene, every node is still visited only once.
    glb.extra = r#""scene":0,"scenes":[{"nodes":[0,0,2]}],"#.into();
    assert_eq!(glb.model().levels()[0].triangles, 2 * 64);

    // A very deep family of nodes needs no deep stack.
    let mut glb = Glb::default();
    glb.mesh("ball", &ball(4), None, "");
    let depth = 200_000;
    glb.nodes = (0..depth).map(|node| format!(r#"{{"children":[{}]}}"#, node + 1)).collect();
    glb.nodes.push(r#"{"mesh":0}"#.into());
    assert_eq!(glb.model().levels()[0].triangles, 64);
}

/// The checksum that PNG wants after every block.
fn crc(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

#[test]
fn bad_textures_are_errors() {
    let with_picture = |encoded: &[u8]| {
        let mut glb = Glb::default();
        glb.encoded_texture(encoded, "image/png");
        glb.materials.push(r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}"#.into());
        glb.mesh("ball", &ball(4), Some(0), "");
        glb
    };
    let unreadable =
        "one of its textures is damaged or of an unknown kind. PNG, JPEG and WebP work";
    assert_eq!(reason(&with_picture(b"this is no picture").file()), unreadable);
    assert_eq!(reason(&with_picture(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").file()), unreadable);

    // A picture that is cut off after its beginning.
    let mut encoded = std::io::Cursor::new(Vec::new());
    filled(64, 64, [1, 2, 3]).write_to(&mut encoded, ImageFormat::Png).unwrap();
    let encoded = encoded.into_inner();
    assert_eq!(reason(&with_picture(&encoded[..encoded.len() / 2]).file()), unreadable);

    // A few bytes that claim to be an enormous picture.
    let mut header = b"IHDR".to_vec();
    header.extend(60_000u32.to_be_bytes());
    header.extend(60_000u32.to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    let mut huge = b"\x89PNG\r\n\x1a\n".to_vec();
    huge.extend(13u32.to_be_bytes());
    huge.extend(&header);
    huge.extend(crc(&header).to_be_bytes());
    huge.extend(0u32.to_be_bytes());
    huge.extend(b"IDAT");
    huge.extend(crc(b"IDAT").to_be_bytes());
    assert_eq!(
        reason(&with_picture(&huge).file()),
        "one of its textures is larger than 8192 pixels"
    );

    // A picture outside of the file.
    let mut glb = with_picture(&encoded);
    let last = glb.views.len() - 1;
    glb.views[last] = r#"{"buffer":0,"byteOffset":4000000000,"byteLength":4000000000}"#.into();
    assert!(reason(&glb.file()).starts_with("it is damaged"));
}

#[test]
fn no_change_of_a_byte_breaks_the_loader() {
    let mut glb = Glb::default();
    let colour = glb.texture(&filled(4, 4, [200, 100, 50]), ImageFormat::Png);
    glb.materials.push(format!(
        r#"{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":{colour}}}}},"normalTexture":{{"index":{colour}}}}}"#
    ));
    glb.mesh("x_LOD0", &ball(3), Some(0), r#""translation":[1,2,3],"#);
    glb.mesh("x_COL_00", &block([1.0; 3]), None, "");
    let file = glb.file();
    assert!(parse(&file).is_ok());
    // Loading returns for every one of them, with a model or with an error.
    let mut loaded = 0;
    for at in 0..file.len() {
        for change in [0x01, 0x80, 0xff] {
            let mut changed = file.clone();
            changed[at] ^= change;
            loaded += usize::from(parse(&changed).is_ok());
        }
    }
    assert!(loaded > 0 && loaded < file.len() * 3);
}

#[test]
fn a_missing_file_is_a_reading_error() {
    let folder = tempfile::tempdir().unwrap();
    let missing = Model::load(&folder.path().join("missing.glb"));
    assert!(matches!(missing, Err(LoadError::Read(_))), "{missing:?}");
    assert!(matches!(Model::load(folder.path()), Err(LoadError::Read(_))));

    let path = folder.path().join("triangle.glb");
    std::fs::write(&path, triangle_glb()).unwrap();
    assert_eq!(Model::load(&path).unwrap().levels()[0].triangles, 1);
    std::fs::write(&path, b"glTF but not really").unwrap();
    let message = Model::load(&path).unwrap_err().to_string();
    assert_eq!(message, "the file cannot be used: it is damaged or not a GLB file");
}

/// The models of the engine, where they are at hand.
pub fn sample(name: &str) -> Option<Model> {
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = project.join("runtime/feasibility").join(name);
    if !path.exists() {
        eprintln!("skipped: {} is not there", path.display());
        return None;
    }
    Some(Model::load(&path).expect("the sample should load"))
}

#[test]
fn a_model_of_the_engine_loads() {
    let Some(model) = sample("chest.glb") else { return };
    let level = &model.levels()[0];
    assert_eq!((model.levels().len(), level.triangles, level.vertices), (1, 50_000, 33_179));
    assert!((level.size[0] - 1.0).abs() < 0.01 && level.size[1] < 0.7, "{:?}", level.size);
    assert_eq!(model.texture_size(), Some((2048, 2048)));
    assert_eq!(model.0.textures.len(), 3);
    assert_eq!(model.collision_shapes(), 0);
}
