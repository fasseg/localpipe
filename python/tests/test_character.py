import base64
import json
import re
import struct
from pathlib import Path

import bpy
import numpy as np
import pytest
from conftest import COLOUR, NORMAL, ORM, fbx_settings, needs_godot, pixel, png, run_godot, run_tool

# Where the bones of the test character begin: metres, Y up, the front towards +Z, its left side at +X.
# The left arm hangs lower than the right one, so that a mix-up of the sides cannot stay unnoticed.
HEADS = {
    "Root": (0, 0, 0.02), "Hips": (0, 0.95, 0.02), "Spine": (0, 1.07, 0.01), "Chest": (0, 1.19, 0),
    "UpperChest": (0, 1.31, 0), "Neck": (0, 1.48, 0), "Head": (0, 1.56, 0.02),
    "LeftShoulder": (0.03, 1.44, 0), "LeftUpperArm": (0.17, 1.42, 0), "LeftLowerArm": (0.36, 1.22, -0.02),
    "LeftHand": (0.53, 1.04, 0.01), "LeftUpperLeg": (0.1, 0.9, 0.02), "LeftLowerLeg": (0.11, 0.5, 0.03),
    "LeftFoot": (0.12, 0.09, 0), "LeftToes": (0.13, 0.03, 0.12),
    "RightShoulder": (-0.03, 1.44, 0), "RightUpperArm": (-0.17, 1.42, 0), "RightLowerArm": (-0.44, 1.41, -0.02),
    "RightHand": (-0.7, 1.4, 0.01), "RightUpperLeg": (-0.1, 0.9, 0.02), "RightLowerLeg": (-0.11, 0.5, 0.03),
    "RightFoot": (-0.12, 0.09, 0), "RightToes": (-0.13, 0.03, 0.12),
}
BONES = list(HEADS)
ENDS = {"Head": (0, 1.8, 0.03), "LeftHand": (0.62, 0.93, 0.02), "RightHand": (-0.87, 1.4, 0.02),
        "LeftToes": (0.13, 0.03, 0.2), "RightToes": (-0.13, 0.03, 0.2), "Hips": (0, 1.07, 0.01),
        "UpperChest": (0, 1.48, 0)}
LEVELS = 3
NAME = "old_guard"

UNREAL = [
    "root", "pelvis", "spine_01", "spine_02", "spine_03", "neck_01", "head",
    "clavicle_l", "upperarm_l", "lowerarm_l", "hand_l", "thigh_l", "calf_l", "foot_l", "ball_l",
    "clavicle_r", "upperarm_r", "lowerarm_r", "hand_r", "thigh_r", "calf_r", "foot_r", "ball_r",
]
BLENDER = [re.sub("(Left|Right)(.*)", lambda match: f"{match[2]}.{match[1][0]}", bone) for bone in BONES]
NAMES = {"godot": BONES, "unity": BONES, "unreal": UNREAL, "blender": BLENDER}


def parent(bone):
    if bone == "Root":
        return ""
    if bone.endswith("Shoulder"):
        return "UpperChest"
    return "Hips" if bone.endswith("UpperLeg") else BONES[BONES.index(bone) - 1]


@pytest.fixture(scope="module")
def character(tmp_path_factory):
    """A figure of tubes, one for every bone but the root, on a skeleton as `rig.py` makes it."""
    path = tmp_path_factory.mktemp("character") / "model.glb"
    levels = [_figure(columns, rings) for columns, rings in [(12, 6), (8, 4), (5, 2)]]
    _write_character(path, levels)
    return path


def _figure(columns, rings):
    """Positions, normals, texture coordinates, bones, weights and triangles."""
    parts, triangles, start = [], [], 0
    for index, bone in enumerate(BONES[1:], 1):
        head = np.array(HEADS[bone], float)
        end = np.array(ENDS.get(bone) or HEADS[BONES[index + 1]], float)
        along, around = np.meshgrid(np.linspace(0.02, 0.98, rings), np.linspace(0, 1, columns + 1), indexing="ij")
        along, around = along.ravel(), around.ravel()
        first = np.cross(end - head, (0.3, 0.2, 0.9))
        first /= np.linalg.norm(first)
        second = np.cross(end - head, first) / np.linalg.norm(end - head)
        angle = around * 2 * np.pi
        normals = np.cos(angle)[:, None] * first + np.sin(angle)[:, None] * second
        normals[around == 1] = normals[around == 0]  # exactly equal on both sides of the seam
        radius = 0.1 if index < 7 else 0.045
        bones = np.zeros((len(along), 4), int) + [index, max(BONES.index(parent(bone)), 1), 0, 0]
        weights = np.zeros((len(along), 4))
        weights[:, 1] = (0.5 - along * 2).clip(0) if index > 1 else 0
        if bone == "UpperChest":  # four bones at once
            bones[:, 2:] = BONES.index("LeftUpperArm"), BONES.index("RightUpperArm")
            weights[:, 2:] = np.stack([normals[:, 0], -normals[:, 0]], -1).clip(0) * 0.3 + 0.05
        weights[:, 0] = 1 - weights[:, 1:].sum(axis=1)
        parts.append((head + along[:, None] * (end - head) + radius * normals, normals,
                      np.stack([around, (index - 1 + along) / 22], -1), bones, weights))
        corner = (np.arange(rings - 1)[:, None] * (columns + 1) + np.arange(columns)).ravel() + start
        below = corner + columns + 1
        triangles += [np.stack([corner, below, corner + 1], -1), np.stack([corner + 1, below, below + 1], -1)]
        start += len(along)
    triangles = np.concatenate(triangles)
    positions, normals, *others = (np.concatenate(values) for values in zip(*parts))
    a, b, c = (positions[triangles[:, corner]] for corner in range(3))
    inside = (np.cross(b - a, c - a) * normals[triangles[:, 0]]).sum(axis=1) < 0
    triangles[inside] = triangles[inside][:, ::-1]
    return positions, normals, *others, triangles


def _write_character(path, levels):
    accessors, views, data = [], [], b""

    def add(values, kind="", code=5126, **more):
        nonlocal data
        block = values.tobytes() if isinstance(values, np.ndarray) else values
        views.append({"buffer": 0, "byteOffset": len(data), "byteLength": len(block)})
        data += block + b"\0" * (-len(block) % 4)
        if kind:
            accessors.append({"bufferView": len(views) - 1, "componentType": code, "type": kind,
                              "count": len(values), **more})
        return len(accessors) - 1 if kind else len(views) - 1

    # Turned bones, as nobody promised that they are straight.
    turns = [np.eye(3) if bone == "Root" else _turned((0.2, 1, 0.5), 25 * index) for index, bone in enumerate(BONES)]
    worlds = [_matrix(turn, HEADS[bone]) for turn, bone in zip(turns, BONES)]
    nodes = []
    for index, bone in enumerate(BONES):
        local = worlds[index] if bone == "Root" else np.linalg.inv(worlds[BONES.index(parent(bone))]) @ worlds[index]
        children = [number for number, other in enumerate(BONES) if parent(other) == bone]
        nodes.append({"name": bone, "translation": local[:3, 3].tolist(), "rotation": _quaternion(local[:3, :3])}
                     | ({"children": children} if children else {}))
    meshes = []
    for number, (positions, normals, uvs, bones, weights, triangles) in enumerate(levels):
        low, high = positions.astype("<f4").min(0).tolist(), positions.astype("<f4").max(0).tolist()
        attributes = {
            "POSITION": add(positions.astype("<f4"), "VEC3", min=low, max=high),
            "NORMAL": add(normals.astype("<f4"), "VEC3"),
            "TEXCOORD_0": add(uvs.astype("<f4"), "VEC2"),
            "JOINTS_0": add(bones.astype("<u2"), "VEC4", 5123),
            "WEIGHTS_0": add(weights.astype("<f4"), "VEC4"),
        }
        indices = triangles.astype("<u4").reshape(-1, 1)
        meshes.append({"name": f"thing_LOD{number}", "primitives": [
            {"attributes": attributes, "indices": add(indices, "SCALAR", 5125), "material": 0}]})
        nodes.append({"name": f"thing_LOD{number}", "mesh": number, "skin": 0})
    binds = np.array([np.linalg.inv(world).T for world in worlds]).astype("<f4").reshape(-1, 16)
    skin = {"joints": list(range(len(BONES))), "skeleton": 0, "inverseBindMatrices": add(binds, "MAT4")}
    images = [{"bufferView": add(png(colour)), "mimeType": "image/png", "name": name}
              for colour, name in [(COLOUR, "color"), (ORM, "orm"), (NORMAL, "normal")]]
    document = {
        "asset": {"version": "2.0"}, "scene": 0,
        "scenes": [{"nodes": [0, *range(len(BONES), len(nodes))]}], "nodes": nodes, "meshes": meshes, "skins": [skin],
        "materials": [{
            "name": "thing", "normalTexture": {"index": 2}, "occlusionTexture": {"index": 1},
            "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 1}},
        }],
        "textures": [{"source": number} for number in range(3)], "images": images,
        "accessors": accessors, "bufferViews": views, "buffers": [{"byteLength": len(data)}],
    }
    text = json.dumps(document).encode()
    text += b" " * (-len(text) % 4)
    path.write_bytes(
        struct.pack("<4sIII4s", b"glTF", 2, 28 + len(text) + len(data), len(text), b"JSON") + text
        + struct.pack("<I4s", len(data), b"BIN\0") + data
    )


def _turned(axis, degrees):
    x, y, z = np.array(axis) / np.linalg.norm(axis)
    cross = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    angle = np.radians(degrees)
    return np.eye(3) + np.sin(angle) * cross + (1 - np.cos(angle)) * cross @ cross


def _matrix(turn, place):
    matrix = np.eye(4)
    matrix[:3, :3], matrix[:3, 3] = turn, place
    return matrix


def _quaternion(turn):
    """As x, y, z, w: the axis that the turn leaves alone."""
    values, vectors = np.linalg.eigh(np.array([
        [turn[0, 0] - turn[1, 1] - turn[2, 2], 0, 0, 0],
        [turn[0, 1] + turn[1, 0], turn[1, 1] - turn[0, 0] - turn[2, 2], 0, 0],
        [turn[0, 2] + turn[2, 0], turn[1, 2] + turn[2, 1], turn[2, 2] - turn[0, 0] - turn[1, 1], 0],
        [turn[2, 1] - turn[1, 2], turn[0, 2] - turn[2, 0], turn[1, 0] - turn[0, 1], np.trace(turn)],
    ]))
    return vectors[:, np.argmax(values)].tolist()


class Character:
    """A GLB with a skeleton as numpy arrays, read without Blender."""

    def __init__(self, path):
        content = Path(path).read_bytes()
        length = struct.unpack_from("<I", content, 12)[0]
        self.document = json.loads(content[20 : 20 + length])
        self._data = content[28 + length :]
        nodes = self.document["nodes"]
        above = {child: index for index, node in enumerate(nodes) for child in node.get("children", [])}
        (skin,) = self.document["skins"]
        self.bones = [nodes[index]["name"] for index in skin["joints"]]
        self.parents = {nodes[index]["name"]: nodes[above[index]]["name"] if index in above else ""
                        for index in skin["joints"]}
        self.worlds = {nodes[index]["name"]: self._world(nodes, above, index) for index in skin["joints"]}
        self.binds = self._accessor(skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)
        self.meshes = {}
        for node in nodes:
            if "mesh" in node:
                assert node["skin"] == 0 and not {"translation", "rotation", "scale", "matrix"} & node.keys()
                (part,) = self.document["meshes"][node["mesh"]]["primitives"]
                self.meshes[node["name"]] = {name: self._accessor(i) for name, i in part["attributes"].items()}
                self.meshes[node["name"]]["triangles"] = self._accessor(part["indices"]).reshape(-1, 3)

    def top(self):
        return [self.document["nodes"][index]["name"] for index in self.document["scenes"][0]["nodes"]]

    def turned(self, turns):
        """The places of all bones after some of them, and all below these, were turned around their heads."""
        worlds = dict(self.worlds)
        for bone, turn in turns:
            head = worlds[bone][:3, 3]
            move = _matrix(turn, head - turn @ head)
            worlds |= {name: move @ world for name, world in worlds.items() if self._belongs(name, bone)}
        return worlds

    def skinned(self, mesh, turns=()):
        """Positions and normals of a mesh after these turns."""
        worlds = self.turned(turns)
        moves = np.array([worlds[name] @ bind for name, bind in zip(self.bones, self.binds)])
        moves = (moves[mesh["JOINTS_0"]] * mesh["WEIGHTS_0"][..., None, None]).sum(axis=1)
        points = np.einsum("nij,nj->ni", moves[:, :3, :3], mesh["POSITION"]) + moves[:, :3, 3]
        normals = np.einsum("nij,nj->ni", moves[:, :3, :3], mesh["NORMAL"])
        return points, normals / np.linalg.norm(normals, axis=1, keepdims=True)

    def _belongs(self, name, bone):
        while name and name != bone:
            name = self.parents[name]
        return name == bone

    def _world(self, nodes, above, index):
        node = nodes[index]
        assert "matrix" not in node and np.allclose(node.get("scale", 1), 1)
        x, y, z, w = node.get("rotation", (0, 0, 0, 1))
        turn = _turned((x, y, z), np.degrees(2 * np.arctan2(np.linalg.norm((x, y, z)), w))) if x or y or z else np.eye(3)
        local = _matrix(turn, node.get("translation", (0, 0, 0)))
        return self._world(nodes, above, above[index]) @ local if index in above else local

    def _accessor(self, index):
        accessor = self.document["accessors"][index]
        kind = {5126: "<f4", 5125: "<u4", 5123: "<u2", 5121: "u1"}[accessor["componentType"]]
        width = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}[accessor["type"]]
        view = self.document["bufferViews"][accessor["bufferView"]]
        start = view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
        values = np.frombuffer(self._data, kind, accessor["count"] * width, start)
        values = values.reshape(-1, width)
        return values.astype(int) if width == 4 and kind != "<f4" else values


def export(folder, model, profile):
    code, messages, output = run_tool("export_character", folder, model=str(model), name=NAME, profile=profile)
    assert code == 0, messages[-1]
    for path in output.iterdir():
        content = path.read_bytes()
        assert str(Path.home()).encode() not in content and str(folder).encode() not in content, path.name
    assert 3 <= len((output / "README.txt").read_text().splitlines()) <= 10
    return output


# Lifts the left arm to the front and outwards, so that all three directions take part.
ARM, AXIS, DEGREES = "LeftUpperArm", (0.3, -0.5, 1), 50


def assert_moves_like(source, level, still, posed, before=()):
    """The vertices are those of the source, and they move with the arm as they should. The files may have
    them in another order, so each one is found by its place before the move."""
    points, normals = source.skinned(level, before)
    expected, leaning = source.skinned(level, [*before, (ARM, _turned(AXIS, DEGREES))])
    nearest, distance = _nearest(points, normals, *still)
    assert distance.max() < 2e-4
    assert len(np.unique(points[nearest].round(4), axis=0)) == len(np.unique(points.round(4), axis=0))
    error = np.linalg.norm(expected[nearest] - posed[0], axis=1).max()
    assert np.linalg.norm(expected - points, axis=1).max() > 0.3, "nothing moved"
    assert error < 5e-4
    assert (leaning[nearest] * posed[1]).sum(axis=1).min() > 0.99


def _vectors(text):
    return np.frombuffer(base64.b64decode(text), "<f4").reshape(-1, 3)


def _nearest(points, normals, others, directions):
    """For each of the others the closest point, and of those in the same place the one that looks the same way."""
    nearest, distances = [], []
    for start in range(0, len(others), 500):
        away = np.linalg.norm(others[start : start + 500, None] - points[None], axis=2)
        looks = directions[start : start + 500] @ normals.T
        found = np.argmax(np.where(away < away.min(axis=1, keepdims=True) + 1e-5, looks, -2), axis=1)
        nearest.append(found)
        distances.append(away[np.arange(len(found)), found])
    return np.concatenate(nearest), np.concatenate(distances)


def stretched(source):
    """The turns that stretch both arms out to the sides, upper arm first."""
    turns = []
    for side, x in (("Left", 1), ("Right", -1)):
        for bone, end in (("UpperArm", "LowerArm"), ("LowerArm", "Hand")):
            worlds = source.turned(turns)
            arm = worlds[side + end][:3, 3] - worlds[side + bone][:3, 3]
            arm /= np.linalg.norm(arm)
            axis = np.cross(arm, (x, 0, 0))
            turns.append((side + bone, _turned(axis, np.degrees(np.arcsin(np.linalg.norm(axis))))))
    return turns


def assert_skeleton(found, source, profile, before=()):
    names = dict(zip(BONES, NAMES[profile])) | {"": ""}
    assert found["skeletons"] == 1 and all(bone["at_rest"] for bone in found["bones"])
    assert {bone["name"]: bone["parent"] for bone in found["bones"]} == {names[b]: names[parent(b)] for b in BONES}
    heads = {bone["name"]: bone["head"] for bone in found["bones"]}
    for bone, world in source.turned(before).items():
        assert np.allclose(heads[names[bone]], world[:3, 3], atol=1e-4), bone


@pytest.fixture(scope="module")
def outputs(character, tmp_path_factory):
    folder = tmp_path_factory.mktemp("exports")
    return {profile: export(folder / profile, character, profile) for profile in NAMES}


@pytest.fixture(scope="module")
def in_godot(outputs, tmp_path_factory):
    """What Godot makes of the files for Godot, and also of those for Unity and Unreal. It reads FBX with
    code that has nothing to do with Blender."""
    folder = tmp_path_factory.mktemp("godot")
    plain = folder / "plain.glb"  # without the import settings
    plain.write_bytes((outputs["godot"] / f"{NAME}.glb").read_bytes())
    files = [path for profile in ("godot", "unity", "unreal") for path in outputs[profile].iterdir()
             if path.name != "README.txt"]
    models = [f"{NAME}.glb", ARM, "plain.glb", ARM, f"{NAME}.fbx", ARM, f"SK_{NAME}.fbx", "upperarm_l"]
    found = run_godot(folder, [*files, plain], "inspect_character.gd", *map(str, AXIS), str(DEGREES), *models)
    for mesh in (mesh for model in found.values() for mesh in model["meshes"]):
        for state in ("still", "posed"):
            mesh[state] = [_vectors(mesh[state][kind]) for kind in ("points", "normals")]
    return found


@needs_godot
def test_godot_makes_a_humanoid(character, in_godot):
    source, found = Character(character), in_godot[f"{NAME}.glb"]
    before = stretched(source)
    assert_skeleton(found, source, "godot", before)
    assert (found["skeleton"], found["unique"]) == ("GeneralSkeleton", True)
    assert found["scale"] == pytest.approx(HEADS["Hips"][1], abs=1e-3)
    assert found["from_reference"] < 0.1
    (mesh,) = found["meshes"]
    assert (mesh["name"], mesh["surfaces"], mesh["skinned"]) == (NAME, 1, True)
    assert mesh["textures"] and mesh["roughness"]
    assert mesh["levels"] > 1  # Godot's own levels of detail
    assert_moves_like(source, source.meshes["thing_LOD0"], mesh["still"], mesh["posed"], before)


@needs_godot
def test_godot_without_the_settings(character, in_godot):
    source, found = Character(character), in_godot["plain.glb"]
    assert_skeleton(found, source, "godot")
    (mesh,) = found["meshes"]
    assert mesh["skinned"] and mesh["levels"] > 1
    assert_moves_like(source, source.meshes["thing_LOD0"], mesh["still"], mesh["posed"])


@needs_godot
@pytest.mark.parametrize(("profile", "file", "names"), [
    ("unity", f"{NAME}.fbx", [f"{NAME}_LOD{number}" for number in range(LEVELS)]),
    ("unreal", f"SK_{NAME}.fbx", [f"SK_{NAME}", *(f"SK_{NAME}_LOD{number}" for number in range(1, LEVELS))]),
])
def test_fbx_in_godot(character, in_godot, profile, file, names):
    source, found = Character(character), in_godot[file]
    assert_skeleton(found, source, profile)
    assert [mesh["name"] for mesh in found["meshes"]] == names
    for number, mesh in enumerate(found["meshes"]):
        assert mesh["skinned"] and mesh["textures"] and mesh["surfaces"] == 1
        assert_moves_like(source, source.meshes[f"thing_LOD{number}"], mesh["still"], mesh["posed"])


def test_blender(character, outputs):
    output = outputs["blender"]
    assert sorted(path.name for path in output.iterdir()) == ["README.txt", f"{NAME}.glb"]
    source, made = Character(character), Character(output / f"{NAME}.glb")
    names = dict(zip(BONES, BLENDER)) | {"": ""}
    assert made.parents == {names[bone]: names[parent(bone)] for bone in BONES}
    assert sorted(made.meshes) == [f"{NAME}_LOD{number}" for number in range(LEVELS)]
    turn = _turned(AXIS, DEGREES)
    for number in range(LEVELS):
        mesh = made.meshes[f"{NAME}_LOD{number}"]
        still, posed = made.skinned(mesh), made.skinned(mesh, [(names[ARM], turn)])
        assert_moves_like(source, source.meshes[f"thing_LOD{number}"], still, posed)
        assert len(mesh["triangles"]) == len(source.meshes[f"thing_LOD{number}"]["triangles"])

    things = load_glb(output / f"{NAME}.glb")
    (skeleton,) = (thing for thing in things if thing.type == "ARMATURE")
    bones = skeleton.data.bones
    for bone, after in [("Hips", "Spine"), ("UpperArm.L", "LowerArm.L"), ("LowerLeg.R", "Foot.R"), ("Foot.L", "Toes.L")]:
        # Blender itself chooses how long a bone with several followers looks.
        reach = bones[after].head_local - bones[bone].head_local
        assert (bones[bone].tail_local - bones[bone].head_local).angle(reach) < 0.01, bone
        assert bones[bone].length == pytest.approx(reach.length, rel=0.1)
    assert bones["Head"].matrix_local.col[1].z > 0.99 and bones["Root"].matrix_local.col[1].y < -0.99
    for bone in ("UpperLeg", "LowerLeg", "Foot", "Toes"):
        left, right = (np.array(bones[f"{bone}.{side}"].matrix_local.to_3x3()) for side in "LR")
        assert np.allclose(left * [[-1], [1], [1]] * [-1, 1, 1], right, atol=1e-3), "not mirrored"
        assert abs(left[0, 0]) > 0.95, "does not bend around its X axis"
    for side in "LR":
        assert bones[f"LowerArm.{side}"].matrix_local.to_3x3().col[2].y < -0.9, "Z does not point to the front"


def load_glb(path):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(path))
    return list(bpy.data.objects)


def test_godot_files(outputs):
    names = ["README.txt", f"{NAME}.glb", f"{NAME}.glb.import"]
    assert sorted(path.name for path in outputs["godot"].iterdir()) == names
    glb = Character(outputs["godot"] / f"{NAME}.glb")
    assert list(glb.meshes) == [NAME] and sorted(glb.top()) == ["Root", NAME]
    weights = glb.meshes[NAME]["WEIGHTS_0"]
    assert weights.shape[1] == 4 and np.allclose(weights.sum(axis=1), 1, atol=1e-5)


def test_unity_files(outputs):
    output = outputs["unity"]
    pictures = [f"{NAME}_BaseMap.png", f"{NAME}_MaskMap.png", f"{NAME}_Normal.png"]
    assert sorted(path.name for path in output.iterdir()) == sorted(["README.txt", f"{NAME}.fbx", *pictures])
    settings, models, geometry, attributes = fbx_settings(output / f"{NAME}.fbx")
    assert settings["UnitScaleFactor"] == 100  # one unit is a metre
    assert (settings["UpAxis"], settings["UpAxisSign"]) == (1, 1)
    levels = [f"{NAME}_LOD{number}" for number in range(LEVELS)]
    assert sorted(models) == sorted([*BONES, *levels])
    assert not any(models[level] for level in levels), "rotation or scale left on an object"
    assert_only_moved(models["Root"], HEADS["Root"])
    assert attributes == {bone: "LimbNode" for bone in BONES}
    assert geometry[levels[0]][:, 1].max() == pytest.approx(1.8, abs=0.02)
    assert pixel(output / pictures[0])[:3] == list(COLOUR)
    assert pixel(output / pictures[1]) == [ORM[2], ORM[0], 0, 255 - ORM[1]]
    assert pixel(output / pictures[2])[:3] == list(NORMAL)


def test_unreal_files(outputs):
    output = outputs["unreal"]
    pictures = [f"T_{NAME}_{suffix}.png" for suffix in ("BC", "N", "ORM")]
    assert sorted(path.name for path in output.iterdir()) == ["README.txt", f"SK_{NAME}.fbx", *pictures]
    settings, models, geometry, attributes = fbx_settings(output / f"SK_{NAME}.fbx")
    assert settings["UnitScaleFactor"] == 1  # one unit is a centimetre
    axes = [settings[name] for name in ("UpAxis", "UpAxisSign", "FrontAxis", "FrontAxisSign")]
    assert axes == [2, 1, 1, -1]  # what Unreal converts to, so it has nothing to do
    levels = [f"SK_{NAME}", *(f"SK_{NAME}_LOD{number}" for number in range(1, LEVELS))]
    assert sorted(models) == sorted([*UNREAL, *levels, f"LODGroup_{NAME}"])
    assert not any(models[thing] for thing in [*levels, f"LODGroup_{NAME}"]), "rotation or scale left on an object"
    x, y, z = HEADS["Root"]
    assert_only_moved(models["root"], (100 * x, -100 * z, 100 * y))
    assert attributes == {bone: "LimbNode" for bone in UNREAL} | {f"LODGroup_{NAME}": "LodGroup"}
    assert geometry[levels[0]][:, 2].max() == pytest.approx(180, abs=2)
    assert pixel(output / pictures[0])[:3] == list(COLOUR)
    assert pixel(output / pictures[1])[:3] == [NORMAL[0], 255 - NORMAL[1], NORMAL[2]]
    assert pixel(output / pictures[2])[:3] == list(ORM)


def assert_only_moved(transforms, place):
    ((kind, values),) = transforms
    assert kind == "Lcl Translation" and np.allclose(values, place, atol=1e-4)


def test_fbx_tree(outputs):
    """Nothing is above the root bone, and Unreal finds the levels in their order below the group."""
    tree = fbx_tree(outputs["unity"] / f"{NAME}.fbx")
    assert sorted(tree[""]) == ["Root", *(f"{NAME}_LOD{number}" for number in range(LEVELS))]
    tree = fbx_tree(outputs["unreal"] / f"SK_{NAME}.fbx")
    assert sorted(tree[""]) == [f"LODGroup_{NAME}", "root"]
    assert tree[f"LODGroup_{NAME}"] == [f"SK_{NAME}", *(f"SK_{NAME}_LOD{number}" for number in range(1, LEVELS))]
    assert tree["root"] == ["pelvis"]


def fbx_tree(path):
    """The names of the objects below each object, in the order of the file."""
    from io_scene_fbx import parse_fbx

    root, _ = parse_fbx.parse(str(path))
    sections = {element.id: element.elems for element in root.elems}
    names = {element.props[0]: element.props[1].split(b"\0")[0].decode()
             for element in sections[b"Objects"] if element.id == b"Model"} | {0: ""}
    tree = {}
    for link in sections[b"Connections"]:
        kind, below, above = link.props[:3]
        if kind == b"OO" and below in names and above in names:
            tree.setdefault(names[above], []).append(names[below])
    return tree


def test_readme_knows_the_capsule(outputs):
    texts = {profile: (output / "README.txt").read_text() for profile, output in outputs.items()}
    for text in (texts["godot"], texts["unity"]):
        assert re.search(r"[Hh]eight to 1\.8\d", text) and " 0.89" in text
    assert "Half Height to 91" in texts["unreal"] and "with -89 as Z" in texts["unreal"]


def test_single_level(tmp_path):
    _write_character(tmp_path / "model.glb", [_figure(5, 2)])
    output = export(tmp_path / "unreal", tmp_path / "model.glb", "unreal")
    _, models, _, _ = fbx_settings(output / f"SK_{NAME}.fbx")
    assert sorted(models) == sorted([*UNREAL, f"SK_{NAME}"])
    readme = export(tmp_path / "blender", tmp_path / "model.glb", "blender") / "README.txt"
    assert "LOD" not in readme.read_text()


def test_model_without_skeleton_is_explained(ball, tmp_path):
    code, messages, _ = run_tool("export_character", tmp_path, model=str(ball), name="ball", profile="godot")
    assert code == 1 and "has no skeleton yet" in messages[-1]["error"]
