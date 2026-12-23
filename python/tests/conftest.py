"""Shared helpers: a small test model, running the tools, and reading GLB files without Blender.

Run with: uv pip install --python runtime/venv-tools/bin/python pytest==9.2.0
          runtime/venv-tools/bin/python -m pytest python/tests
"""
import json
import os
import shutil
import struct
import subprocess
import sys
import zlib
from pathlib import Path

import bpy
import numpy as np
import pytest

ROOT = Path(__file__).resolve().parents[2]
REAL_MODEL = ROOT / "runtime/feasibility/chest.glb"
SECRET = "a secret prompt"

# The tools that need no Blender are also tested directly. At the end, like in the tools themselves.
sys.path.append(str(ROOT / "python/tools"))

# One pixel value per channel, so that every test can see where a channel ended up.
COLOUR = (200, 100, 50)
ORM = (240, 60, 180)  # occlusion, roughness, metallic
NORMAL = (128, 90, 250)


def run_tool(tool, folder, **request):
    """Runs a tool like the app does. Returns its exit code and its messages."""
    output = folder / "output"
    output.mkdir(parents=True)
    file = folder / "request.json"
    file.write_text(json.dumps({**request, "output": str(output)}))
    done = subprocess.run(
        [sys.executable, "-I", str(ROOT / f"python/tools/{tool}.py"), str(file)],
        capture_output=True, text=True, timeout=120, check=False,
    )
    messages = [json.loads(line) for line in done.stdout.splitlines()]
    for number, message in enumerate(messages[:-1], 1):
        assert message["step"] == number and message["stage"] and message["steps"] >= number
    if done.returncode == 0:
        assert sorted(messages[-1]["files"]) == sorted(path.name for path in output.iterdir())
        assert messages[-2]["step"] == messages[-2]["steps"]
    return done.returncode, messages, output


def prepare(folder, model, **changes):
    request = {
        "model": str(model), "name": "thing", "size": 2.0, "size_axis": "height", "tilt": 0.0,
        "turn": 0, "pivot": "bottom", "grid": 0.0, "triangles": 1000, "levels": 4, "collision": "none", "pieces": 4,
    }
    return run_tool("prepare", folder, **{**request, **changes})


@pytest.fixture(scope="session")
def ball(tmp_path_factory):
    """A ball of radius 0.5 with a nose towards +Z, a texture seam, a crumb, and the prompt of the
    engine in the file."""
    normals, uvs, triangles = _sphere()
    positions = normals * (0.5 + 0.3 * np.maximum(normals[:, 2:], 0) ** 16)
    crumb = np.array([[0.7, 0, 0], [0.705, 0, 0], [0.7, 0.005, 0]])
    triangles = np.concatenate([triangles, [[len(positions), len(positions) + 1, len(positions) + 2]]])
    positions = np.concatenate([positions, crumb])
    normals = np.concatenate([normals, [[0, 0, 1]] * 3])
    uvs = np.concatenate([uvs, [[0, 0]] * 3])

    path = tmp_path_factory.mktemp("model") / "ball.glb"
    write_glb(path, positions, normals, uvs, triangles, [png(COLOUR), png(ORM), png(NORMAL)])
    return path


def _sphere():
    """Normals, which are also the positions, texture coordinates and triangles. The texture starts
    at +Z and goes around over +X."""
    rings, columns = 32, 64
    v, u = np.meshgrid(np.linspace(0, 1, rings + 1), np.linspace(0, 1, columns + 1), indexing="ij")
    normals = directions(np.stack([u, v], -1))
    normals[:, -1] = normals[:, 0]  # exactly equal on both sides of the seam
    normals[0], normals[-1] = (0, 1, 0), (0, -1, 0)
    corner = np.arange(rings)[:, None] * (columns + 1) + np.arange(columns)
    below = corner + columns + 1
    triangles = np.concatenate([
        np.stack([corner, below, corner + 1], -1)[1:].reshape(-1, 3),
        np.stack([corner + 1, below, below + 1], -1)[:-1].reshape(-1, 3),
    ])
    return normals.reshape(-1, 3), np.stack([u, v], -1).reshape(-1, 2), triangles


def directions(uvs):
    """Where the places of the texture are on the sphere."""
    around, down = uvs[..., 0] * 2 * np.pi, uvs[..., 1] * np.pi
    return np.stack([np.sin(down) * np.sin(around), np.cos(down), np.sin(down) * np.cos(around)], -1)


# What the normal map of a model means by green, and what its tangents say about it.
RELIEFS = ["green up", "green down", "no tangents"]


def bumpy_ball(path, relief):
    """A ball whose normal map has a bump in the middle of the left and the right side (-X and +X).
    The picture of the left one is mirrored on the model, so its tangents have the other sign."""
    normals, uvs, triangles = _sphere()
    left = np.repeat(uvs[triangles][..., 0].mean(axis=1) > 0.5, 3)
    normals, uvs = normals[triangles].reshape(-1, 3), uvs[triangles].reshape(-1, 2)
    around = uvs[:, 0] * 2 * np.pi
    uvs[left, 0] = 1.5 - uvs[left, 0]
    side = np.where(left, -1, 1)
    # Along the picture to the right. Its cross product with the normal is up on the right side.
    tangents = np.column_stack([np.cos(around) * side, 0 * around, -np.sin(around) * side, side])
    picture = _two_bumps()
    if relief == "green down":
        tangents[:, 3] *= -1
        picture[..., 1] = 255 - picture[..., 1]
    write_glb(path, normals / 2, normals, uvs, np.arange(len(normals)).reshape(-1, 3),
              [png(COLOUR), png(ORM), png(picture)], None if relief == "no tangents" else tangents)
    return path


def _two_bumps(side=128):
    """A normal map by the rules of glTF: red leans to the right, green leans up."""
    middle = (np.arange(side) + 0.5) / side
    x, y = np.meshgrid((middle % 0.5 - 0.25) / 0.2, (0.5 - middle) / 0.2)
    inside = np.hypot(x, y) < 1
    lean = np.stack([x, y], -1) * inside[..., None] * 0.7
    values = np.concatenate([lean, np.sqrt(1 - (lean**2).sum(-1, keepdims=True))], axis=-1)
    return np.round((values + 1) * 127.5).astype(np.uint8)


def share_of_bumps(positions, uvs, triangles, picture, green_up=True):
    """How much of the relief of a `bumpy_ball` leans away from the middle of its bump, as a bump
    does. Works with the triangles themselves, whatever the file says about tangents."""
    corners, flat = positions[triangles].astype(float), uvs[triangles].astype(float)
    first, second = corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0]
    (a, b), (c, d) = (flat[:, 1] - flat[:, 0]).T, (flat[:, 2] - flat[:, 0]).T
    area = a * d - b * c
    usable = np.abs(area) > 1e-9
    sign = np.sign(area)[:, None]
    right = (first * d[:, None] - second * b[:, None]) * sign
    up = (first * c[:, None] - second * a[:, None]) * sign
    right, up = (v / np.maximum(np.linalg.norm(v, axis=1, keepdims=True), 1e-12) for v in (right, up))
    size = picture.shape[0]
    column, row = (flat.mean(axis=1) * size).astype(int).clip(0, size - 1).T
    red, green = (picture[row, column, :2] * 2.0 - 1).T
    lean = right * red[:, None] + up * green[:, None] * (1 if green_up else -1)
    middle = corners.mean(axis=1)
    centre = np.zeros_like(middle)
    centre[:, 0] = np.where(middle[:, 0] > 0, positions[:, 0].max(), positions[:, 0].min())
    relief = usable & (np.hypot(red, green) > 0.2)
    assert relief.sum() > 50
    return ((lean * (middle - centre)).sum(axis=1) > 0)[relief].mean()


def read_picture(path):
    """Rows from top to bottom, values 0 to 1."""
    image = bpy.data.images.load(str(path))
    image.colorspace_settings.name = "Non-Color"
    width, height = image.size
    return np.array(image.pixels).reshape(height, width, -1)[::-1]


def png(colour, side=8):
    """A picture of one colour, or of an array of colours."""
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    if isinstance(colour, tuple):
        colour = np.full((side, side, 3), colour, np.uint8)
    rows = b"".join(b"\0" + row.tobytes() for row in colour)
    header = struct.pack(">IIBBBBB", colour.shape[1], colour.shape[0], 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def write_glb(path, positions, normals, uvs, triangles, pictures, tangents=None):
    """The same structure that the engine writes."""
    blocks = [array.astype("<f4").tobytes() for array in (positions, normals, uvs)]
    blocks += [triangles.astype("<u4").tobytes(), *pictures]
    attributes = {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}
    accessors = [
        {"bufferView": 0, "componentType": 5126, "type": "VEC3", "count": len(positions),
         "min": positions.min(0).tolist(), "max": positions.max(0).tolist()},
        {"bufferView": 1, "componentType": 5126, "type": "VEC3", "count": len(normals)},
        {"bufferView": 2, "componentType": 5126, "type": "VEC2", "count": len(uvs)},
        {"bufferView": 3, "componentType": 5125, "type": "SCALAR", "count": triangles.size},
    ]
    if tangents is not None:
        attributes["TANGENT"] = len(accessors)
        accessors.append({"bufferView": len(blocks), "componentType": 5126, "type": "VEC4", "count": len(tangents)})
        blocks.append(tangents.astype("<f4").tobytes())
    views, data = [], b""
    for block in blocks:
        views.append({"buffer": 0, "byteOffset": len(data), "byteLength": len(block)})
        data += block + b"\0" * (-len(block) % 4)
    document = {
        "asset": {"version": "2.0", "extras": {"prompt": SECRET}},
        "scene": 0,
        "scenes": [{"nodes": [0], "extras": {"prompt": SECRET}}],
        "nodes": [{"mesh": 0, "extras": {"prompt": SECRET}}],
        "meshes": [{"primitives": [{
            "attributes": attributes, "indices": 3, "material": 0,
        }]}],
        "materials": [{
            "pbrMetallicRoughness": {
                "baseColorTexture": {"index": 0}, "metallicRoughnessTexture": {"index": 1},
            },
            "occlusionTexture": {"index": 1}, "normalTexture": {"index": 2}, "doubleSided": True,
        }],
        "textures": [{"source": number} for number in range(3)],
        "images": [{"bufferView": 4 + number, "mimeType": "image/png"} for number in range(3)],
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


class Glb:
    """A GLB file as numpy arrays. `meshes` maps names to dictionaries of the attributes. Only in files
    with `placed` nodes these may have a position."""

    def __init__(self, path, placed=False):
        content = path.read_bytes()
        length = struct.unpack_from("<I", content, 12)[0]
        self.document = json.loads(content[20 : 20 + length])
        self._data = content[28 + length :]
        self.meshes = {}
        for node in self.document["nodes"]:
            assert placed or not {"translation", "rotation", "scale", "matrix"} & node.keys(), "leftover transform"
            mesh = self.document["meshes"][node["mesh"]]
            assert placed or mesh["name"] == node["name"]
            assert len(mesh["primitives"]) == 1
            part = mesh["primitives"][0]
            values = {name: self._accessor(index) for name, index in part["attributes"].items()}
            values["triangles"] = self._accessor(part["indices"]).reshape(-1, 3).astype(int)
            values["material"] = part.get("material")
            self.meshes[mesh["name"]] = values

    def places(self):
        """The name of the mesh, the turn and the position in the world of every node."""
        nodes, found = self.document["nodes"], []

        def visit(index, turn, position):
            node = nodes[index]
            assert "scale" not in node and "matrix" not in node
            position = position + turn @ np.array(node.get("translation", (0, 0, 0)), float)
            turn = turn @ _turn(*node.get("rotation", (0, 0, 0, 1)))
            found.append((self.document["meshes"][node["mesh"]]["name"], turn, position))
            for child in node.get("children", []):
                visit(child, turn, position)

        for index in self.document["scenes"][0]["nodes"]:
            visit(index, np.eye(3), np.zeros(3))
        return found

    def levels(self):
        return [mesh for name, mesh in sorted(self.meshes.items()) if "_LOD" in name]

    def shapes(self):
        return [mesh for name, mesh in sorted(self.meshes.items()) if "_COL_" in name]

    def pictures(self):
        return {image["name"]: self._view(image["bufferView"]) for image in self.document["images"]}

    def _accessor(self, index):
        accessor = self.document["accessors"][index]
        kind = {5126: "<f4", 5125: "<u4", 5123: "<u2"}[accessor["componentType"]]
        width = {"SCALAR": 1, "VEC2": 2, "VEC3": 3}[accessor["type"]]
        values = np.frombuffer(self._view(accessor["bufferView"]), kind, accessor["count"] * width)
        return values.reshape(-1, width)

    def _view(self, index):
        view = self.document["bufferViews"][index]
        start = view.get("byteOffset", 0)
        return self._data[start : start + view["byteLength"]]


def _turn(x, y, z, w):
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
    ])


def bounds(mesh):
    return mesh["POSITION"].min(axis=0), mesh["POSITION"].max(axis=0)


def assert_convex(points, triangles, size):
    """Closed, facing outwards, and no vertex in front of any face."""
    edges = np.concatenate([triangles[:, [0, 1]], triangles[:, [1, 2]], triangles[:, [2, 0]]])
    edges = {tuple(edge) for edge in edges.tolist()}
    assert len(edges) == len(triangles) * 3
    assert all((b, a) in edges for a, b in edges)
    a, b, c = (points[triangles[:, corner]].astype(float) for corner in range(3))
    normals = np.cross(b - a, c - a)
    lengths = np.linalg.norm(normals, axis=1)
    solid = lengths > size * size * 1e-7  # the direction of slivers is only rounding noise
    normals = normals[solid] / lengths[solid, None]
    assert (points @ normals.T - (normals * a[solid]).sum(axis=1)).max() < size * 1e-4


def load_fbx(path):
    """Imports an FBX into an empty scene, which has metres, Z up and the front towards -Y."""
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.fbx(filepath=str(path))
    return {thing.name: thing for thing in bpy.data.objects}


def corners(thing):
    points = np.array([vertex.co for vertex in thing.data.vertices]) @ np.array(thing.matrix_world)[:3, :3].T
    return points.min(axis=0), points.max(axis=0)


def pixel(path):
    image = bpy.data.images.load(str(path))
    return [round(value * 255) for value in image.pixels[: image.channels]]


def fbx_settings(path):
    """The raw values, which decide about scale and rotation in the engines."""
    from io_scene_fbx import parse_fbx

    root, _ = parse_fbx.parse(str(path))
    sections = {element.id: element for element in root.elems}
    settings = {
        item.props[0].decode(): item.props[4]
        for element in sections[b"GlobalSettings"].elems if element.id == b"Properties70"
        for item in element.elems if len(item.props) == 5
    }
    models, geometry, attributes = {}, {}, {}
    for element in sections[b"Objects"].elems:
        name = element.props[1].split(b"\0")[0].decode() if len(element.props) > 1 else ""
        if element.id == b"Model":
            models[name] = [
                (item.props[0].decode(), list(item.props[4:]))
                for part in element.elems if part.id == b"Properties70"
                for item in part.elems if item.props[0].startswith(b"Lcl")
            ]
        elif element.id == b"Geometry":
            points = next(part.props[0] for part in element.elems if part.id == b"Vertices")
            geometry[name] = np.array(points).reshape(-1, 3)
        elif element.id == b"NodeAttribute":
            attributes[name] = element.props[2].decode()
    return settings, models, geometry, attributes


needs_godot = pytest.mark.skipif(not shutil.which("godot"), reason="Godot is not installed")


def run_godot(folder, files, script, *arguments):
    """Imports the files into an empty project and returns what the script there finds out."""
    project = folder / "project"
    project.mkdir()
    (project / "project.godot").write_text("config_version=5\n")
    for file in (*files, Path(__file__).with_name(script)):
        shutil.copy(file, project)
    # Godot's own folders go to the temporary folder too, away from the user's settings.
    folders = {f"XDG_{kind}_HOME": str(folder / kind) for kind in ("CONFIG", "DATA", "CACHE")}
    godot = ["godot", "--headless", "--path", str(project)]
    options = {"env": {**os.environ, **folders}, "capture_output": True, "text": True, "timeout": 120}
    subprocess.run([*godot, "--import"], **options, check=True)
    result = subprocess.run([*godot, "--script", f"res://{script}", "--", *arguments], **options, check=True)
    return json.loads(next(line for line in result.stdout.splitlines() if line.startswith("RESULT "))[7:])


def inspect_with_godot(model, folder):
    return run_godot(folder, [model], "inspect_scene.gd", f"res://{model.name}")
