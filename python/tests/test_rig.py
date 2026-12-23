"""The skeleton and the weights of a character, read from the finished file without Blender."""
import json
import struct

import numpy as np
import pytest
from conftest import COLOUR, NORMAL, ORM, SECRET, png, run_tool

# Every bone and its parent, in the order of `Bone::ALL` in crates/core/src/rig.rs.
_SIDE = [
    ("Shoulder", "UpperChest"), ("UpperArm", "Shoulder"), ("LowerArm", "UpperArm"), ("Hand", "LowerArm"),
    ("UpperLeg", "Hips"), ("LowerLeg", "UpperLeg"), ("Foot", "LowerLeg"), ("Toes", "Foot"),
]
BONES = [
    ("Root", None), ("Hips", "Root"), ("Spine", "Hips"), ("Chest", "Spine"), ("UpperChest", "Chest"),
    ("Neck", "UpperChest"), ("Head", "Neck"),
    *[(side + bone, parent if parent in ("UpperChest", "Hips") else side + parent)
      for side in ("Left", "Right") for bone, parent in _SIDE],
]
NAMES = [name for name, _ in BONES]
ARM, LEG = ["UpperArm", "LowerArm", "Hand"], ["UpperLeg", "LowerLeg", "Foot", "Toes"]
TRUNK = ["Hips", "Spine", "Chest", "UpperChest"]

# A figure of 1.8 metres with its arms to the sides. The legs are closer together than a cube of
# the tool is wide, and a bag floats behind the back without touching it.
JOINTS = {
    "hips": (0, 0.95, 0), "chest": (0, 1.3, 0), "neck": (0, 1.47, 0), "head": (0, 1.58, 0),
    "left_shoulder": (0.18, 1.4, 0), "left_elbow": (0.42, 1.4, 0), "left_wrist": (0.66, 1.4, 0),
    "left_hip": (0.08, 0.92, 0), "left_knee": (0.08, 0.5, 0), "left_ankle": (0.08, 0.09, 0),
    "left_toes": (0.08, 0.03, 0.13),
}
JOINTS.update({name.replace("left", "right"): (-x, y, z) for name, (x, y, z) in list(JOINTS.items()) if "left" in name})
MIDDLE = {
    "trunk": ((0, 0.85, 0), (0, 1.5, 0), 0.15), "neck": ((0, 1.42, 0), (0, 1.6, 0), 0.05),
    "head": ((0, 1.55, 0), (0, 1.8, 0), 0.11), "bag": ((0, 1.15, -0.25), (0, 1.35, -0.25), 0.05),
}
LEFT = {
    "arm": ((0.1, 1.4, 0), (0.78, 1.4, 0), 0.05), "leg": ((0.08, 0.97, 0), (0.08, 0.02, 0), 0.075),
    "foot": ((0.08, 0.045, -0.06), (0.08, 0.045, 0.2), 0.045),
}


def _tube(start, end, radius, columns, rings):
    """A closed tube with rounded ends and a texture seam along it: positions, normals, texture
    coordinates and triangles. Its left and right half mirror each other exactly."""
    start, end = np.array(start, float), np.array(end, float)
    along = (end - start) / np.linalg.norm(end - start)
    first = np.cross(along, [0, 0, 1] if abs(along[2]) < 0.9 else [0, 1, 0])
    first /= np.linalg.norm(first)
    second = np.cross(along, first)
    angle = np.arange(columns + 1) * 2 * np.pi / columns
    opposite = (columns // 2 - np.arange(columns + 1)) % columns
    cosine, sine = np.cos(angle), np.sin(angle)
    # Rounded, so that both ends of the seam and both halves are equal to the last digit.
    cosine, sine = ((cosine - cosine[opposite]) / 2).round(12) + 0.0, ((sine + sine[opposite]) / 2).round(12) + 0.0
    v = np.linspace(0, 1, rings + 1)
    slope = (2 * v - 1)[:, None, None]
    flat = np.sqrt(1 - slope**6)
    around = cosine[:, None] * first + sine[:, None] * second
    positions = start + (end - start) * v[:, None, None] + radius * flat * around
    normals = np.linalg.norm(end - start) * flat * around + 6 * radius * slope**5 * along
    normals /= np.linalg.norm(normals, axis=2, keepdims=True)
    uvs = np.stack(np.meshgrid(np.linspace(0, 1, columns + 1), v), -1)
    corner = np.arange(rings)[:, None] * (columns + 1) + np.arange(columns)
    right, below, across = corner + 1, corner + columns + 1, corner + columns + 2
    # The squares are cut the other way in every other quarter, so that the halves mirror each other.
    quarter = (np.arange(columns) * 4 // columns) % 2 == 0
    one_way = np.moveaxis(np.array([[corner, right, below], [right, across, below]]), 1, -1)
    other_way = np.moveaxis(np.array([[corner, right, across], [corner, across, below]]), 1, -1)
    triangles = np.where(quarter[:, None], one_way, other_way).reshape(-1, 3)
    positions, normals = positions.reshape(-1, 3), normals.reshape(-1, 3)
    a, b, c = (positions[triangles[:, number]] for number in range(3))
    faces = np.cross(b - a, c - a)
    triangles = triangles[np.linalg.norm(faces, axis=1) > 1e-12]  # none at the tips, where a ring is one point
    return positions, normals, uvs.reshape(-1, 2), triangles


def _figure(columns, rings):
    """Positions, normals, texture coordinates, triangles, and the part of every vertex."""
    parts = {name: _tube(*shape, columns, rings) for name, shape in {**MIDDLE, **LEFT}.items()}
    for name in LEFT:
        positions, normals, uvs, triangles = parts[name]
        parts[f"left {name}"] = parts.pop(name)
        parts[f"right {name}"] = (positions * [-1, 1, 1] + 0.0, normals * [-1, 1, 1] + 0.0, uvs, triangles[:, ::-1])
    start, pieces, owner = 0, [], []
    for name, (positions, normals, uvs, triangles) in parts.items():
        a, b, c = (positions[triangles[:, number]] for number in range(3))
        if (np.cross(b - a, c - a) * normals[triangles[:, 0]]).sum() < 0:
            triangles = triangles[:, ::-1]
        pieces.append((positions, normals, uvs, triangles + start))
        owner += [name] * len(positions)
        start += len(positions)
    positions, normals, uvs, triangles = (np.concatenate(values) for values in zip(*pieces))
    return positions.astype(np.float32), normals.astype(np.float32), uvs, triangles, np.array(owner)


def _write_model(path, levels):
    """A model as the step before leaves it: levels of detail that share one material."""
    pictures = [png(COLOUR), png(ORM), png(NORMAL)]
    blocks, accessors, meshes = [], [], []
    for number, (positions, normals, uvs, triangles, _) in enumerate(levels):
        first = len(blocks)
        blocks += [positions.astype("<f4").tobytes(), normals.astype("<f4").tobytes(), uvs.astype("<f4").tobytes(),
                   triangles.astype("<u4").tobytes()]
        accessors += [
            {"bufferView": first, "componentType": 5126, "type": "VEC3", "count": len(positions),
             "min": positions.min(0).tolist(), "max": positions.max(0).tolist()},
            {"bufferView": first + 1, "componentType": 5126, "type": "VEC3", "count": len(normals)},
            {"bufferView": first + 2, "componentType": 5126, "type": "VEC2", "count": len(uvs)},
            {"bufferView": first + 3, "componentType": 5125, "type": "SCALAR", "count": triangles.size},
        ]
        meshes.append({"name": f"figure_LOD{number}", "primitives": [{
            "attributes": {"POSITION": first, "NORMAL": first + 1, "TEXCOORD_0": first + 2},
            "indices": first + 3, "material": 0,
        }]})
    views, data = [], b""
    for block in blocks + pictures:
        views.append({"buffer": 0, "byteOffset": len(data), "byteLength": len(block)})
        data += block + b"\0" * (-len(block) % 4)
    document = {
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": list(range(len(meshes)))}],
        "nodes": [{"name": mesh["name"], "mesh": number} for number, mesh in enumerate(meshes)],
        "meshes": meshes,
        "materials": [{
            "name": "figure", "extras": {"prompt": SECRET},
            "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 1}},
            "occlusionTexture": {"index": 1}, "normalTexture": {"index": 2},
        }],
        "textures": [{"source": number} for number in range(3)],
        "images": [
            {"name": f"figure_{role}", "bufferView": len(blocks) + number, "mimeType": "image/png"}
            for number, role in enumerate(("color", "orm", "normal"))
        ],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": len(data)}],
    }
    text = json.dumps(document).encode()
    text += b" " * (-len(text) % 4)
    path.write_bytes(
        struct.pack("<4sII", b"glTF", 2, 28 + len(text) + len(data))
        + struct.pack("<I4s", len(text), b"JSON") + text
        + struct.pack("<I4s", len(data), b"BIN\0") + data
    )


class Rigged:
    """A character file as numpy arrays: the levels of detail, and where its bones are at rest."""

    def __init__(self, path):
        content = path.read_bytes()
        length = struct.unpack_from("<I", content, 12)[0]
        self.document = json.loads(content[20 : 20 + length])
        self.data = content[28 + length :]
        nodes = self.document["nodes"]
        self.levels = {}
        for node in nodes:
            if "mesh" in node:
                part, = self.document["meshes"][node["mesh"]]["primitives"]
                values = {name: self._accessor(index) for name, index in part["attributes"].items()}
                values["triangles"] = self._accessor(part["indices"]).reshape(-1, 3).astype(int)
                self.levels[node["name"]] = values
        self.skin, = self.document["skins"]
        self.bones = [nodes[index] for index in self.skin["joints"]]
        self.parents = {nodes[child]["name"]: node["name"] for node in nodes for child in node.get("children", [])}
        self.rest = {}
        for node in self.bones:  # parents come first
            local = np.eye(4)
            local[:3, :3] = _turn(*node.get("rotation", (0, 0, 0, 1)))
            local[:3, 3] = node.get("translation", (0, 0, 0))
            parent = self.parents.get(node["name"])
            self.rest[node["name"]] = self.rest[parent] @ local if parent else local
        self.inverse = self._accessor(self.skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)

    def head(self, bone):
        return self.rest[bone][:3, 3]

    def weights(self, level):
        """A row for every vertex, a column for every bone."""
        values = self.levels[level]
        dense = np.zeros((len(values["POSITION"]), len(NAMES)))
        np.add.at(dense, (np.arange(len(dense))[:, None], values["JOINTS_0"].astype(int)), values["WEIGHTS_0"])
        return dense

    def of(self, level, *bones):
        """How much every vertex follows these bones together."""
        return self.weights(level)[:, [NAMES.index(bone) for bone in bones]].sum(axis=1)

    def posed(self, level, **turns):
        """The vertices after turning bones around their starts: name = (axis in the world, degrees)."""
        now = {}
        for name in NAMES:
            parent = self.parents.get(name)
            now[name] = now[parent] @ np.linalg.inv(self.rest[parent]) @ self.rest[name] if parent else self.rest[name]
            if name in turns:
                turn = np.eye(4)
                turn[:3, :3] = _around(*turns[name])
                place = np.eye(4)
                place[:3, 3] = now[name][:3, 3]
                now[name] = place @ turn @ np.linalg.inv(place) @ now[name]
        values = self.levels[level]
        points = np.column_stack([values["POSITION"].astype(float), np.ones(len(values["POSITION"]))])
        moved = np.stack([points @ (now[name] @ self.inverse[bone]).T for bone, name in enumerate(NAMES)], axis=1)
        chosen = np.take_along_axis(moved, values["JOINTS_0"].astype(int)[:, :, None], axis=1)
        return (chosen * values["WEIGHTS_0"][:, :, None].astype(float)).sum(axis=1)[:, :3]

    def _accessor(self, index):
        accessor = self.document["accessors"][index]
        kind = {5126: "<f4", 5125: "<u4", 5123: "<u2", 5121: "u1"}[accessor["componentType"]]
        width = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}[accessor["type"]]
        view = self.document["bufferViews"][accessor["bufferView"]]
        assert "byteStride" not in view
        return np.frombuffer(self.view(accessor["bufferView"]), kind, accessor["count"] * width).reshape(-1, width)

    def view(self, index):
        view = self.document["bufferViews"][index]
        start = view.get("byteOffset", 0)
        return self.data[start : start + view["byteLength"]]


def _turn(x, y, z, w):
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
    ])


def _around(axis, degrees):
    x, y, z = np.array(axis, float) / np.linalg.norm(axis)
    across = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    angle = np.radians(degrees)
    return np.eye(3) + np.sin(angle) * across + (1 - np.cos(angle)) * across @ across


def rig(folder, model, **changes):
    request = {"model": str(model), "name": "figure", "joints": JOINTS, "softness": 0.5}
    return run_tool("rig", folder, **{**request, **changes})


@pytest.fixture(scope="session")
def figure(tmp_path_factory):
    """The model and its two levels of detail as they were written."""
    levels = [_figure(24, 40), _figure(12, 16)]
    path = tmp_path_factory.mktemp("figure") / "figure.glb"
    _write_model(path, levels)
    return path, levels


@pytest.fixture(scope="session")
def rigged(figure, tmp_path_factory):
    code, messages, output = rig(tmp_path_factory.mktemp("rigged"), figure[0])
    assert code == 0, messages[-1]
    return Rigged(output / "model.glb")


def test_file_is_as_agreed(figure, rigged):
    document = rigged.document
    assert [node["name"] for node in rigged.bones] == NAMES
    assert rigged.parents == {name: parent for name, parent in BONES if parent}
    assert rigged.skin["joints"] == list(range(len(NAMES)))
    meshes = [node for node in document["nodes"] if "mesh" in node]
    assert [node["name"] for node in meshes] == ["figure_LOD0", "figure_LOD1"]
    assert [document["meshes"][node["mesh"]]["name"] for node in meshes] == ["figure_LOD0", "figure_LOD1"]
    for node in meshes:
        assert node["skin"] == 0 and not {"translation", "rotation", "scale", "matrix"} & node.keys()
    assert len(document["nodes"]) == len(NAMES) + 2  # no shapes for collisions
    roots = [document["nodes"][index]["name"] for index in document["scenes"][0]["nodes"]]
    assert sorted(roots) == ["Root", "figure_LOD0", "figure_LOD1"]
    assert all("scale" not in node and "matrix" not in node for node in rigged.bones)
    # The rest pose is the pose in which the surface was attached.
    for bone, name in enumerate(NAMES):
        assert np.allclose(rigged.rest[name] @ rigged.inverse[bone], np.eye(4), atol=1e-5)
    # The surface and its look are those of the model, number for number.
    for (positions, normals, uvs, triangles, _), level in zip(figure[1], rigged.levels.values()):
        assert np.array_equal(level["POSITION"], positions) and np.array_equal(level["NORMAL"], normals)
        assert np.array_equal(level["TEXCOORD_0"], uvs.astype(np.float32))
        assert np.array_equal(level["triangles"], triangles)
    content = figure[0].read_bytes()
    source = json.loads(content[20 : 20 + struct.unpack_from("<I", content, 12)[0]])
    material = {key: value for key, value in source["materials"][0].items() if key != "extras"}
    assert document["materials"] == [material] and document["textures"] == source["textures"]
    pictures = {image["name"]: rigged.view(image["bufferView"]) for image in document["images"]}
    assert pictures == {"figure_color": png(COLOUR), "figure_orm": png(ORM), "figure_normal": png(NORMAL)}
    assert SECRET.encode() not in rigged.view(0) and "extras" not in json.dumps(document)


def test_bones_start_at_the_joints(figure, rigged):
    joints = {name: np.array(place, float) for name, place in JOINTS.items()}
    ground = float(figure[1][0][0][:, 1].min())
    starts = {
        "Hips": joints["hips"], "Spine": joints["hips"] + (joints["chest"] - joints["hips"]) / 3,
        "Chest": joints["hips"] + (joints["chest"] - joints["hips"]) * 2 / 3, "UpperChest": joints["chest"],
        "Neck": joints["neck"], "Head": joints["head"], "Root": np.array([0, ground, 0]),
    }
    for side in ("Left", "Right"):
        for bone, joint in zip(ARM + LEG, ("shoulder", "elbow", "wrist", "hip", "knee", "ankle", "toes")):
            starts[side + bone] = joints[f"{side.lower()}_{joint}"]
    for name, start in starts.items():
        assert np.allclose(rigged.head(name), start, atol=1e-5), name
    # A collar bone starts near the middle, just below the neck.
    collar = rigged.head("LeftShoulder")
    assert 0 < collar[0] < 0.08 and joints["chest"][1] < collar[1] < joints["neck"][1]
    assert np.allclose(rigged.head("RightShoulder"), collar * [-1, 1, 1], atol=1e-6)


def test_bones_run_along_their_y_and_mirror_each_other(rigged):
    chains = [["Hips", "Spine", "Chest", "UpperChest", "Neck", "Head"]]
    chains += [[side + bone for bone in ["Shoulder", *ARM]] for side in ("Left", "Right")]
    chains += [[side + bone for bone in LEG] for side in ("Left", "Right")]
    for chain in chains:
        for bone, child in zip(chain, chain[1:]):
            along = rigged.head(child) - rigged.head(bone)
            assert np.allclose(rigged.rest[bone][:3, 1], along / np.linalg.norm(along), atol=1e-5), bone
    assert np.allclose(rigged.rest["Head"][:3, 1], (0, 1, 0), atol=1e-5)
    assert np.allclose(rigged.rest["LeftHand"][:3, 1], (1, 0, 0), atol=0.05)
    mirror = np.diag([-1.0, 1, 1])
    for name in NAMES:
        axes = rigged.rest[name][:3, :3]
        assert np.allclose(axes.T @ axes, np.eye(3), atol=1e-5) and np.linalg.det(axes) > 0
        if name.startswith("Left"):
            other = rigged.rest[name.replace("Left", "Right")][:3, :3]
            assert np.allclose(other, mirror @ axes @ np.diag([-1.0, 1, 1]), atol=1e-5), name
    # As in Godot's humanoid: the palms face down, the knees bend backwards around the X of the shin.
    assert np.allclose(rigged.rest["LeftHand"][:3, 2], (0, -1, 0), atol=0.05)
    assert np.allclose(np.abs(rigged.rest["LeftLowerLeg"][:3, 0]), (1, 0, 0), atol=1e-5)


def test_weights_are_valid(rigged):
    for name, level in rigged.levels.items():
        weights, bones = level["WEIGHTS_0"], level["JOINTS_0"]
        assert weights.dtype == np.float32 and weights.shape == bones.shape == (len(level["POSITION"]), 4)
        assert weights.min() >= 0 and np.abs(weights.sum(axis=1) - 1).max() < 1e-6, name
        assert bones.max() < len(NAMES) and (bones[weights == 0] == 0).all()
        assert (bones[weights > 0] > 0).all(), "the root carries nothing"
        assert (weights[:, :-1] >= weights[:, 1:]).all()


def test_both_sides_get_the_same(figure, rigged):
    positions = figure[1][0][0]
    weights = rigged.weights("figure_LOD0")
    places = {place.tobytes(): number for number, place in enumerate(positions)}
    partner = np.array([places[(place * np.float32([-1, 1, 1]) + np.float32(0)).tobytes()] for place in positions])
    swapped = [NAMES.index(_other_side(name)) for name in NAMES]
    difference = np.abs(weights - weights[partner][:, swapped])
    assert difference.max() < 0.02 and difference.mean() < 1e-4, (difference.max(), difference.mean())


def _other_side(bone):
    for side, other in (("Left", "Right"), ("Right", "Left")):
        if bone.startswith(side):
            return other + bone[len(side):]
    return bone


def test_parts_follow_their_own_bones(figure, rigged):
    positions, _, _, _, owner = figure[1][0]
    x, y = positions[:, 0], positions[:, 1]
    left_leg = rigged.of("figure_LOD0", *["Left" + bone for bone in LEG])
    right_leg = rigged.of("figure_LOD0", *["Right" + bone for bone in LEG])
    arms = rigged.of("figure_LOD0", *[side + bone for side in ("Left", "Right") for bone in ARM])
    # The legs almost touch, and still none follows the other.
    assert right_leg[np.isin(owner, ["left leg", "left foot"])].max() == 0
    assert left_leg[np.isin(owner, ["right leg", "right foot"])].max() == 0
    assert left_leg[(owner == "left leg") & (y < 0.8)].min() > 0.99
    # Lifting an arm does not drag the side of the body along.
    assert arms[(owner == "trunk") & (np.abs(x) < 0.12) & (y < 1.3)].max() == 0
    assert rigged.of("figure_LOD0", "Head")[owner == "head"].min() > 0.99
    assert rigged.of("figure_LOD0", "LeftHand")[(owner == "left arm") & (x > 0.71)].min() > 0.95
    assert rigged.of("figure_LOD0", "RightFoot", "RightToes")[owner == "right foot"].min() > 0.95
    # The bag touches nothing. It goes with the back, the nearest part, as a whole.
    bag = owner == "bag"
    assert rigged.of("figure_LOD0", *TRUNK)[bag].min() == 1
    assert np.ptp(rigged.weights("figure_LOD0")[bag], axis=0).max() == 0, "it keeps its shape"


def test_joints_bend_without_seams_or_collapse(figure, rigged):
    positions, _, _, triangles, owner = figure[1][0]
    bent = rigged.posed("figure_LOD0", LeftLowerArm=((0, 1, 0), -90), RightLowerLeg=((1, 0, 0), 90))
    # Vertices at the same place, on both sides of a texture seam, stay together.
    _, place, amount = np.unique(positions, axis=0, return_inverse=True, return_counts=True)
    place = place.reshape(-1)
    assert (amount > 1).sum() > 100
    order = np.argsort(place, kind="stable")
    same = order[1:][place[order][1:] == place[order][:-1]], order[:-1][place[order][1:] == place[order][:-1]]
    level = rigged.levels["figure_LOD0"]
    assert np.array_equal(level["WEIGHTS_0"][same[0]], level["WEIGHTS_0"][same[1]])
    assert np.array_equal(level["JOINTS_0"][same[0]], level["JOINTS_0"][same[1]])
    assert np.array_equal(bent[same[0]], bent[same[1]])
    # The wrist went where a right angle at the elbow takes it, the hand and the foot kept their shape.
    hand = (owner == "left arm") & (positions[:, 0] > 0.71)
    turned = (positions[hand] - JOINTS["left_elbow"])[:, [2, 1, 0]] * [-1, 1, 1] + JOINTS["left_elbow"]
    assert np.allclose(bent[hand], turned, atol=1e-4)
    # A bent arm and a bent leg lose little of their volume, and no edge is stretched far.
    for part in ("left arm", "right leg"):
        own = triangles[owner[triangles[:, 0]] == part]
        assert 0.9 < _volume(bent, own) / _volume(positions.astype(float), own) < 1.05, part
    edges = np.concatenate([triangles[:, [0, 1]], triangles[:, [1, 2]], triangles[:, [2, 0]]])
    before = np.linalg.norm(positions[edges[:, 0]] - positions[edges[:, 1]], axis=1)
    after = np.linalg.norm(bent[edges[:, 0]] - bent[edges[:, 1]], axis=1)
    assert (after[before > 1e-4] / before[before > 1e-4]).max() < 2.5


def _volume(positions, triangles):
    a, b, c = (positions[triangles[:, corner]] for corner in range(3))
    return abs(float((a * np.cross(b, c)).sum()) / 6)


def test_levels_move_alike(rigged):
    pose = {
        "LeftUpperArm": ((0, 0, 1), -70), "LeftLowerArm": ((0, 1, 0), -90), "RightUpperArm": ((0, 0, 1), -80),
        "LeftUpperLeg": ((1, 0, 0), -80), "LeftLowerLeg": ((1, 0, 0), 90), "Spine": ((0, 1, 0), 30),
    }

    def gaps(**turns):
        """How far every vertex of the simple level is from the nearest vertex of the detailed one."""
        detailed, simple = rigged.posed("figure_LOD0", **turns), rigged.posed("figure_LOD1", **turns)
        return np.array([np.linalg.norm(detailed - place, axis=1).min() for place in simple])

    # The simple level stays on the detailed one: no further away than the stretched surface explains.
    assert (gaps(**pose) - gaps()).max() < 0.015


def test_softness_widens_the_joints(figure, tmp_path):
    found = {}
    for softness in (0.0, 1.0):
        code, _, output = rig(tmp_path / str(softness), figure[0], softness=softness)
        assert code == 0
        found[softness] = Rigged(output / "model.glb")
    positions, owner = figure[1][0][0], figure[1][0][4]
    arm = owner == "left arm"

    def shared(softness):
        """The length of the arm around the elbow that follows both of its bones."""
        elbow = [NAMES.index("LeftUpperArm"), NAMES.index("LeftLowerArm")]
        weights = found[softness].weights("figure_LOD0")[arm][:, elbow]
        along = positions[arm][(weights > 0.05).all(axis=1), 0]
        return np.ptp(along) if len(along) else 0.0

    # Hard: at most one ring of vertices at the elbow follows both. Soft: a good part of the arm.
    assert shared(0.0) < 0.02 and 0.08 < shared(1.0) < 0.2
    rigid = [(found[softness].weights("figure_LOD0").max(axis=1) > 0.99).mean() for softness in (0.0, 1.0)]
    assert rigid[0] > 0.9 and rigid[1] < 0.6


def test_same_request_same_file(figure, rigged, tmp_path):
    _, _, output = rig(tmp_path, figure[0])
    again = Rigged(output / "model.glb")
    assert again.document == rigged.document and again.data == rigged.data


def test_model_that_is_not_ready_is_explained(ball, tmp_path):
    code, messages, _ = rig(tmp_path, ball)
    assert code == 1 and messages[-1]["error"].startswith("This model is not ready for games yet.")


def test_model_with_skeleton_is_explained(figure, tmp_path):
    code, _, output = rig(tmp_path / "first", figure[0])
    assert code == 0
    code, messages, _ = rig(tmp_path / "second", output / "model.glb")
    assert code == 1 and messages[-1]["error"].startswith("This model has a skeleton already.")


@pytest.mark.parametrize("change", [
    # The bone of the head goes on far above the model, hands and toes beside it.
    {"head": (0, 1.86, 0)},
    {"left_wrist": (0.86, 1.4, 0), "right_toes": (-0.08, 0.02, 0.3)},
    {"left_wrist": (0.7, 1.4, 0.15), "right_wrist": (-0.7, 1.4, -0.15)},
])
def test_joints_at_the_edge_are_fine(figure, tmp_path, change):
    code, messages, output = rig(tmp_path, figure[0], joints={**JOINTS, **change})
    assert code == 0, messages[-1]
    found = Rigged(output / "model.glb")
    assert np.allclose(found.weights("figure_LOD0").sum(axis=1), 1, atol=1e-5)


OUTSIDE = "The joint '{}' is far outside the model. Drag it into the body and try again."


@pytest.mark.parametrize("change, message", [
    ({"left_wrist": (5, 1.4, 0)}, OUTSIDE.format("left wrist")),
    # Inside the box around the model, but in the air under the arm.
    ({"right_elbow": (-0.6, 0.6, 0)}, OUTSIDE.format("right elbow")),
    ({"left_knee": JOINTS["left_ankle"]},
     "The joints 'left knee' and 'left ankle' are at the same place. Drag them apart and try again."),
    ({"head": None}, "Some joints are missing. Place all 18 joints and try again."),
])
def test_bad_joints_are_explained(figure, tmp_path, change, message):
    joints = {name: place for name, place in {**JOINTS, **change}.items() if place is not None}
    code, messages, output = rig(tmp_path, figure[0], joints=joints)
    assert code == 1 and messages[-1]["error"] == message
    assert not list(output.iterdir())
