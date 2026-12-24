"""Reads a prepared model and writes it with a skeleton, without Blender in between: every number
of the surface and every byte of the pictures stays as it is. Reads and adds animations, too."""
import copy
import json
import re
import struct
from dataclasses import dataclass

import numpy as np

from protocol import ToolError

_KINDS = {5120: "i1", 5121: "u1", 5122: "<i2", 5123: "<u2", 5125: "<u4", 5126: "<f4"}
_WIDTHS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}
_VERTICES, _CORNERS = 34962, 34963  # what a part of the file is for
_DESCRIPTION = ("componentType", "type", "normalized")  # what says how to read the numbers of a vertex

NOT_READY = "This model is not ready for games yet. Make it ready first, then give it a skeleton."
BROKEN = "The 3D model could not be opened. Create it again and repeat this step."


@dataclass(frozen=True)
class Level:
    """One level of detail. `values` maps the names of glTF (POSITION, NORMAL, ...) to arrays with
    a row per vertex; `described` keeps what the file says about each of them."""

    values: dict
    described: dict
    corners: np.ndarray
    material: object


@dataclass(frozen=True)
class Model:
    levels: list  # the most detailed first
    looks: dict  # materials, textures, samplers and images as in the file
    pictures: list  # the bytes of every image, or None if it is not inside the file


def read(path):
    """The levels of detail of a prepared model."""
    try:
        document, data = _parts(path.read_bytes())
    except (OSError, ValueError, KeyError, struct.error) as error:
        raise ToolError(BROKEN, repr(error)) from error
    if document.get("skins"):
        raise ToolError("This model has a skeleton already. Take the model as it was before, without a skeleton.")
    try:
        levels = _levels(document, data)
        pictures = [
            _view(document, data, image["bufferView"]) if "bufferView" in image else None
            for image in document.get("images", [])
        ]
    except (KeyError, IndexError, ValueError, TypeError) as error:
        raise ToolError(BROKEN, repr(error)) from error
    if not levels:
        raise ToolError(NOT_READY, f"nodes: {[node.get('name') for node in document.get('nodes', [])]}")
    looks = {key: document[key] for key in ("materials", "textures", "samplers", "images") if key in document}
    return Model(levels, _without_extras(copy.deepcopy(looks)), pictures)


def _parts(content):
    magic, version, _ = struct.unpack_from("<4sII", content, 0)
    length, kind = struct.unpack_from("<I4s", content, 12)
    if magic != b"glTF" or version != 2 or kind != b"JSON":
        raise ValueError("not a GLB file")
    document = json.loads(content[20 : 20 + length])
    return document, content[28 + length :]


def _levels(document, data):
    """The meshes named `..._LOD<n>` in the order of their numbers."""
    found = []
    for node in document.get("nodes", []):
        match = re.search(r"_LOD(\d+)$", node.get("name", ""))
        if not match or "mesh" not in node:
            continue
        if {"translation", "rotation", "scale", "matrix"} & node.keys():
            raise ToolError(NOT_READY, f"{node['name']} has a transform")
        parts = document["meshes"][node["mesh"]]["primitives"]
        if len(parts) != 1 or "indices" not in parts[0] or parts[0].get("mode", 4) != 4:
            raise ToolError(NOT_READY, f"{node['name']} has {len(parts)} parts")
        found.append((int(match[1]), _level(document, data, parts[0])))
    return [level for _, level in sorted(found, key=lambda item: item[0])]


def _level(document, data, part):
    if "JOINTS_0" in part["attributes"]:
        raise ToolError("This model has a skeleton already. Take the model as it was before, without a skeleton.")
    values = {name: _accessor(document, data, index) for name, index in part["attributes"].items()}
    described = {
        name: {key: value for key, value in document["accessors"][index].items() if key in _DESCRIPTION}
        for name, index in part["attributes"].items()
    }
    if "POSITION" not in values or "NORMAL" not in values:
        raise ToolError(NOT_READY, f"attributes: {sorted(values)}")
    corners = _accessor(document, data, part["indices"]).reshape(-1, 3).astype(np.uint32)
    return Level(values, described, corners, part.get("material"))


def _accessor(document, data, index):
    accessor = document["accessors"][index]
    if "sparse" in accessor or "bufferView" not in accessor or accessor["count"] < 1:
        raise ValueError("an accessor without plain data")
    kind, width = np.dtype(_KINDS[accessor["componentType"]]), _WIDTHS[accessor["type"]]
    view = document["bufferViews"][accessor["bufferView"]]
    start = view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
    stride = view.get("byteStride", kind.itemsize * width)
    rows = np.lib.stride_tricks.as_strided(
        np.frombuffer(data, np.uint8, offset=start, count=(accessor["count"] - 1) * stride + kind.itemsize * width),
        (accessor["count"], kind.itemsize * width), (stride, 1),
    )
    return np.ascontiguousarray(rows).view(kind).reshape(accessor["count"], width)


def _view(document, data, index):
    view = document["bufferViews"][index]
    start = view.get("byteOffset", 0)
    return data[start : start + view["byteLength"]]


def _without_extras(value):
    """Custom properties stay out of the file, because the engine stores the complete prompt in them."""
    if isinstance(value, dict):
        return {key: _without_extras(item) for key, item in value.items() if key != "extras"}
    if isinstance(value, list):
        return [_without_extras(item) for item in value]
    return value


def write(path, model, name, bones, bound):
    """Saves the levels on one skeleton.

    `bones` has a name, the number of its parent (or -1), a position and a turn (seen from the
    parent) and the inverse bind matrix for every bone, parents first. `bound` has the numbers of
    the bones and their weights for every vertex of every level.
    """
    file = _File()
    nodes = _bone_nodes(bones)
    roots = [number for number, bone in enumerate(bones) if bone[1] < 0]
    matrices = np.array([matrix.T for *_, matrix in bones], "<f4").reshape(-1, 16)
    skin = {
        "name": name,
        "joints": list(range(len(bones))),
        "skeleton": roots[0],
        "inverseBindMatrices": file.accessor(matrices, {"componentType": 5126, "type": "MAT4"}),
    }
    meshes = []
    for number, (level, (joints, weights)) in enumerate(zip(model.levels, bound)):
        meshes.append({"name": f"{name}_LOD{number}", "primitives": [_part(file, level, joints, weights)]})
        nodes.append({"name": f"{name}_LOD{number}", "mesh": number, "skin": 0})
    looks = copy.deepcopy(model.looks)
    for image, picture in zip(looks.get("images", []), model.pictures):
        if picture is not None:
            image["bufferView"] = file.view(picture)
    document = {
        "asset": {"version": "2.0", "generator": "localpipe"},
        "scene": 0,
        "scenes": [{"name": "Scene", "nodes": roots + list(range(len(bones), len(nodes)))}],
        "nodes": nodes,
        "meshes": meshes,
        "skins": [skin],
        **looks,
        "accessors": file.accessors,
        "bufferViews": file.views,
        "buffers": [{"byteLength": len(file.data)}],
    }
    _save(path, document, file.data)


def _save(path, document, data):
    text = json.dumps(document, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    path.write_bytes(
        struct.pack("<4sII", b"glTF", 2, 28 + len(text) + len(data))
        + struct.pack("<I4s", len(text), b"JSON") + text
        + struct.pack("<I4s", len(data), b"BIN\0") + bytes(data)
    )


def read_animations(path, names):
    """The bones as in `read_bones`, and the animations with these names, each as the values of its
    channels by bone and kind. Every channel has a value for every frame, whole numbers as they are."""
    document, data = _parts(path.read_bytes())
    nodes, animations = document["nodes"], {}
    for animation in document["animations"]:
        if animation["name"] in names:
            animations[animation["name"]] = {
                (nodes[channel["target"]["node"]]["name"], channel["target"]["path"]):
                    _accessor(document, data, animation["samplers"][channel["sampler"]]["output"])
                for channel in animation["channels"]
            }
    return _bones(document), animations


def read_bones(path):
    """Where every bone begins at rest and how it is turned (3 x 3), both in the space of the model, by name."""
    return _bones(_parts(path.read_bytes())[0])


def _bones(document):
    nodes, bones = document["nodes"], {}

    def visit(index, place, turn):
        node = nodes[index]
        # Blender writes a size of 1.0000001 here and there.
        if "matrix" in node or not np.allclose(node.get("scale", 1), 1, atol=1e-4):
            raise ValueError(f"{node['name']} has a size")
        place = place + turn @ np.array(node.get("translation", (0, 0, 0)), float)
        turn = turn @ turns(np.array([node.get("rotation", (0, 0, 0, 1))], float))[0]
        if index in joints:
            bones[node["name"]] = place, turn
        for child in node.get("children", []):
            visit(child, place, turn)

    joints = document["skins"][0]["joints"]
    for index in document["scenes"][0]["nodes"]:
        visit(index, np.zeros(3), np.eye(3))
    return bones


def turns(quaternions):
    """Rotation matrices from rows of x, y, z, w, which may have any length."""
    x, y, z, w = (quaternions / np.linalg.norm(quaternions, axis=1, keepdims=True)).T
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
    ]).transpose(2, 0, 1)


def add_animations(path, animations):
    """Adds animations to a finished file with a skeleton. Each has a name, the seconds at which its
    frames are shown, and channels: the name of a bone, "translation" or "rotation", and a row per frame."""
    document, data = _parts(path.read_bytes())
    file = _File(data, document["bufferViews"], document["accessors"])
    joints = {document["nodes"][index]["name"]: index for index in document["skins"][0]["joints"]}
    shared = {}  # animations of the same length have the same times
    document["animations"] = []
    for name, times, channels in animations:
        if len(times) not in shared:
            shared[len(times)] = file.accessor(times[:, None], {"componentType": 5126, "type": "SCALAR"}, bounds=True)
        samplers, targets = [], []
        for bone, kind, values in channels:
            described = {"componentType": 5126, "type": "VEC3"}
            if kind == "rotation":  # 16 bits are exact to a hundredth of a degree
                values, described = np.rint(values * 32767), {"componentType": 5122, "type": "VEC4", "normalized": True}
            targets.append({"sampler": len(samplers), "target": {"node": joints[bone], "path": kind}})
            samplers.append({"input": shared[len(times)], "output": file.accessor(values, described)})
        document["animations"].append({"name": name, "channels": targets, "samplers": samplers})
    document |= {"bufferViews": file.views, "accessors": file.accessors, "buffers": [{"byteLength": len(file.data)}]}
    _save(path, document, file.data)


def _bone_nodes(bones):
    nodes = [
        {"name": name, "translation": _numbers(position), "rotation": _numbers(turn)}
        for name, _, position, turn, _ in bones
    ]
    for number, (_, parent, _, _, _) in enumerate(bones):
        if parent >= 0:
            nodes[parent].setdefault("children", []).append(number)
    return nodes


def _part(file, level, joints, weights):
    """A level as it was, and what binds it to the bones."""
    attributes = {
        key: file.accessor(values, level.described[key], _VERTICES, bounds=key == "POSITION")
        for key, values in level.values.items()
    }
    attributes["JOINTS_0"] = file.accessor(joints, {"componentType": 5121, "type": "VEC4"}, _VERTICES)
    attributes["WEIGHTS_0"] = file.accessor(weights, {"componentType": 5126, "type": "VEC4"}, _VERTICES)
    part = {"attributes": attributes, "indices": file.accessor(_smallest(level.corners), None, _CORNERS)}
    if level.material is not None:
        part["material"] = level.material
    return part


def _numbers(values):
    return [float(value) for value in values]


def _smallest(corners):
    """Short numbers for the corners if the vertices are few enough, as game engines like it."""
    return corners.reshape(-1, 1).astype("<u2" if corners.max(initial=0) < 65535 else "<u4")


class _File:
    """The binary part of a GLB while it grows."""

    def __init__(self, data=b"", views=(), accessors=()):
        self.data = bytearray(data)
        self.views = list(views)
        self.accessors = list(accessors)

    def view(self, content, purpose=None):
        self.data += b"\0" * (-len(self.data) % 4)
        self.views.append({"buffer": 0, "byteOffset": len(self.data), "byteLength": len(content)})
        if purpose:
            self.views[-1]["target"] = purpose
        self.data += content
        self.data += b"\0" * (-len(self.data) % 4)
        return len(self.views) - 1

    def accessor(self, values, described, purpose=None, bounds=False):
        if described is None:
            described = {"componentType": 5123 if values.dtype.itemsize == 2 else 5125, "type": "SCALAR"}
        kind = np.dtype(_KINDS[described["componentType"]])
        view = self.view(values.astype(kind).tobytes(), purpose)
        accessor = {"bufferView": view, **described, "count": len(values)}
        if bounds:
            accessor["min"], accessor["max"] = _numbers(values.min(axis=0)), _numbers(values.max(axis=0))
        self.accessors.append(accessor)
        return len(self.accessors) - 1
