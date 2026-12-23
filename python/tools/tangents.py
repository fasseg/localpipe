"""What the tangents of a GLB say about its normal map. Blender ignores them on import."""
import json
import struct
from pathlib import Path

import numpy as np

TYPES = {5120: "i1", 5121: "u1", 5122: "<i2", 5123: "<u2", 5125: "<u4", 5126: "<f4"}
WIDTHS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}


def green_points_down(path):
    """Whether green means "down in the picture" in the normal map of this file.

    By the rules of glTF it means up. The engine writes it the other way round, with tangents that
    make up for it. Everything that computes its own tangents would show dents as bumps.
    """
    glb = _Glb(path)
    votes = 0.0
    for mesh in glb.document["meshes"]:
        for part in mesh["primitives"]:
            names = part["attributes"]
            slot = glb.normal_map(part).get("texCoord", 0)
            if {"NORMAL", "TANGENT", f"TEXCOORD_{slot}"} <= names.keys() and "indices" in part:
                votes += _vote(*(glb.values(names[name]) for name in ("POSITION", "NORMAL", "TANGENT")),
                               glb.values(names[f"TEXCOORD_{slot}"]), glb.values(part["indices"]))
    return votes > 0


def _vote(positions, normals, tangents, uvs, indices):
    """The area where green points down, minus the area where it points up."""
    triangles = indices.reshape(-1, 3).astype(int)
    corners, flat = positions[triangles], uvs[triangles]
    first, second = corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0]
    flat_first, flat_second = flat[:, 1] - flat[:, 0], flat[:, 2] - flat[:, 0]
    mirrored = flat_first[:, 0] * flat_second[:, 1] - flat_second[:, 0] * flat_first[:, 1]
    # On the surface, this direction is down in the picture: v of glTF grows downwards.
    down = (second * flat_first[:, :1] - first * flat_second[:, :1]) * np.sign(mirrored)[:, None]
    green = (np.cross(normals, tangents[:, :3]) * tangents[:, 3:])[triangles].sum(axis=1)
    areas = np.linalg.norm(np.cross(first, second), axis=1)
    return float((np.sign((green * down).sum(axis=1)) * areas).sum())


class _Glb:
    def __init__(self, path):
        content = Path(path).read_bytes()
        length = struct.unpack_from("<I", content, 12)[0]
        self.document = json.loads(content[20 : 20 + length])
        self._data = content[28 + length :]

    def normal_map(self, part):
        if "material" not in part:
            return {}
        return self.document["materials"][part["material"]].get("normalTexture", {})

    def values(self, index):
        accessor = self.document["accessors"][index]
        view = self.document["bufferViews"][accessor["bufferView"]]
        kind, width = np.dtype(TYPES[accessor["componentType"]]), WIDTHS[accessor["type"]]
        start = view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
        shape = (accessor["count"], width)
        steps = (view.get("byteStride", kind.itemsize * width), kind.itemsize)
        values = np.ndarray(shape, kind, self._data, start, steps)
        return values.astype(float) / (np.iinfo(kind).max if accessor.get("normalized") else 1)
