import re
from itertools import combinations
from pathlib import Path

import bpy
import numpy as np
import pytest
from conftest import (
    COLOUR, NORMAL, ORM, Glb, assert_convex, bounds, corners, fbx_settings, inspect_with_godot, load_fbx, needs_godot,
    pixel, png, run_tool,
)

ALL = ["wall", "half_wall", "doorway", "archway", "window", "post", "floor", "stairs", "ramp"]
WALLS = ["wall", "half_wall", "doorway", "archway", "window"]
OF_FLOOR = ["floor", "stairs", "ramp"]
WALL_SIZE, FLOOR_SIZE = 1.1, 0.7
# Grid, height, thickness and pivot, from a hut to a hangar.
SIZES = [
    (3.0, 3.0, 0.2, "corner"), (3.0, 3.0, 0.2, "center"), (1.3, 2.0, 0.05, "corner"), (2.5, 2.7, 0.35, "center"),
    (10.0, 10.0, 1.0, "corner"), (10.0, 10.0, 0.05, "center"), (10.0, 2.0, 0.1, "corner"),
]


@pytest.fixture(scope="module")
def pictures(tmp_path_factory):
    """Paths of two different materials, one for walls and one for floors."""
    folder = tmp_path_factory.mktemp("pictures")
    for name, colour in (("wall", COLOUR), ("floor", COLOUR[::-1])):
        for role, value in (("base_color", colour), ("normal", NORMAL), ("orm", ORM)):
            (folder / f"{name}_{role}.png").write_bytes(png(value, side=8 if name == "wall" else 16))
    return {f"{path.stem}": str(path) for path in folder.iterdir()}


def make(folder, pictures, grid=3.0, height=3.0, thickness=0.2, pivot="corner", **changes):
    request = {
        "name": "hut", "grid": grid, "height": height, "thickness": thickness, "pivot": pivot, "pieces": ALL,
        **pictures, "wall_size": WALL_SIZE, "floor_size": FLOOR_SIZE,
    }
    code, messages, output = run_tool("make_pieces", folder, **{**request, **changes})
    if code == 0:
        assert messages[-1]["files"] == ["sample.glb", "pieces.glb"]
    return code, messages, output


class Set:
    """The pieces of one job, moved so that their pivot is on the crossing of grid lines."""

    def __init__(self, folder, pictures, sizes):
        self.grid, self.height, self.thickness, self.pivot = sizes
        _, _, self.output = make(folder, pictures, *sizes)
        self.pieces = Glb(self.output / "pieces.glb", placed=True)
        self.sample = Glb(self.output / "sample.glb", placed=True)
        self.post = -2 * bounds(self.pieces.meshes["hut_post_LOD0"])[0][0]

    def middle(self, kind):
        """From the crossing to the pivot."""
        if self.pivot == "corner" or kind == "post":
            return np.zeros(3)
        along = self.grid / (4 if kind == "half_wall" else 2)
        return np.array([along, 0, self.grid / 2 if kind in OF_FLOOR else 0])

    def model(self, kind):
        return self.pieces.meshes[f"hut_{kind}_LOD0"]

    def triangles(self, kind):
        """The corners of every triangle in the cell at the origin, their texture places and normals."""
        mesh = self.model(kind)
        points = mesh["POSITION"].astype(float) + self.middle(kind)
        return tuple(values[mesh["triangles"]] for values in (points, mesh["TEXCOORD_0"].astype(float), mesh["NORMAL"]))

    def shapes(self, kind):
        found = [mesh for name, mesh in sorted(self.pieces.meshes.items()) if name.startswith(f"hut_{kind}_COL_")]
        return [(mesh["POSITION"].astype(float) + self.middle(kind), mesh["triangles"]) for mesh in found]

    def repeats(self, kind):
        """Per metre, always a whole number per grid step."""
        size = FLOOR_SIZE if kind in OF_FLOOR else WALL_SIZE
        return max(1, int(self.grid / size + 0.5)) / self.grid


@pytest.fixture(scope="module", params=SIZES, ids=lambda sizes: "-".join(map(str, sizes)))
def built(request, pictures, tmp_path_factory):
    return Set(tmp_path_factory.mktemp("built"), pictures, request.param)


@pytest.fixture(scope="module")
def usual(pictures, tmp_path_factory):
    return Set(tmp_path_factory.mktemp("usual"), pictures, SIZES[0])


def across(points):
    return np.cross(points[:, 1] - points[:, 0], points[:, 2] - points[:, 0])


def volume(points):
    return float((points[:, 0] * np.cross(points[:, 1], points[:, 2])).sum() / 6)


def test_size_and_place(built):
    grid, height, half = built.grid, built.height, built.thickness / 2
    post = built.post / 2
    assert half < post < half * 1.2 + 0.03
    expected = {
        "half_wall": ([0, 0, -half], [grid / 2, height, half]),
        "post": ([-post, 0, -post], [post, height, post]),
        "floor": ([0, -2 * half, 0], [grid, 0, grid]),
        "stairs": ([0, 0, 0], [grid, height, grid]),
        "ramp": ([0, 0, 0], [grid, height, grid]),
    }
    for kind in ALL:
        low, high = expected.get(kind, ([0, 0, -half], [grid, height, half]))
        if kind == "stairs":
            high = [grid, height, grid - min(0.005, half / 10)]
        for points in (built.triangles(kind)[0].reshape(-1, 3), np.concatenate([p for p, _ in built.shapes(kind)])):
            assert np.allclose(points.min(axis=0), low, atol=1e-5 * grid), kind
            assert np.allclose(points.max(axis=0), high, atol=1e-5 * grid), kind
            high = expected.get(kind, (low, high))[1]


def test_surfaces_are_closed_and_face_outwards(built):
    for kind in ALL:
        mesh = built.model(kind)
        _, index = np.unique(mesh["POSITION"], axis=0, return_inverse=True)
        faces = index.reshape(-1)[mesh["triangles"]]
        edges = np.concatenate([faces[:, [0, 1]], faces[:, [1, 2]], faces[:, [2, 0]]])
        edges, counts = np.unique(edges, axis=0, return_counts=True)
        assert (counts == 1).all(), kind
        assert {tuple(edge) for edge in edges.tolist()} == {(b, a) for a, b in edges.tolist()}, kind

        points, _, normals = built.triangles(kind)
        facing = across(points)
        assert (np.linalg.norm(facing, axis=1) > 1e-7).all(), kind
        assert np.allclose(np.linalg.norm(normals, axis=2), 1, atol=1e-3)
        # Only the edges of hollow tops and sides lean; the light still falls on them as if flat.
        cosine = (facing[:, None] * normals).sum(axis=2) / np.linalg.norm(facing, axis=1)[:, None]
        assert cosine.min() > 0.7, kind
        assert len(points) < 500


def test_collision_follows_the_shape(built):
    for kind in ALL:
        shapes = built.shapes(kind)
        for points, triangles in shapes:
            assert_convex(points, triangles, max(built.grid, built.height))
        solid = sum(volume(points[triangles]) for points, triangles in shapes)
        # Hollow by some millimetres, and steps instead of a slope.
        tolerance = 0.25 if kind == "stairs" else 0.02 + 0.02 / built.height
        assert volume(built.triangles(kind)[0]) == pytest.approx(solid, rel=tolerance), kind
        assert len(shapes) == {"doorway": 3, "window": 4, "archway": 14}.get(kind, 1)


def test_a_character_can_use_stairs_and_doors(built):
    grid, height = built.grid, built.height
    for kind in ("stairs", "ramp"):
        ((points, triangles),) = built.shapes(kind)
        # The way up begins at the floor in front and ends at the floor above, without a step.
        assert any(np.allclose(point, [0, 0, grid], atol=1e-5) for point in points)
        assert any(np.allclose(point, [0, height, 0], atol=1e-5) for point in points)
    steps = np.unique(built.triangles("stairs")[0][..., 1][built.triangles("stairs")[2][..., 1] > 0.99].round(4))
    assert np.allclose(np.diff(steps), steps[0], atol=1e-3) and 0.16 < steps[0] < 0.2
    for kind in ("doorway", "archway"):
        # Nothing is in the way of somebody 1.5 m tall and 0.5 m wide.
        for points, _ in built.shapes(kind):
            low, high = points.min(axis=0), points.max(axis=0)
            beside = high[0] < grid / 2 - 0.249 or low[0] > grid / 2 + 0.249
            assert beside or points[np.abs(points[:, 0] - grid / 2) < 0.25][:, 1].min(initial=9) > 1.5


def test_neighbours_touch_everywhere(built):
    """The ends of all walls are equal, and nothing in between has a corner that the neighbour lacks."""
    def edge(kind, axis, value):
        points = built.triangles(kind)[0].reshape(-1, 3)
        points = points[np.abs(points[:, axis] - value) < 1e-5]
        return {tuple(point) for point in np.delete(points, axis, axis=1).round(5).tolist()}

    grid, height = built.grid, built.height
    end = edge("wall", 0, 0)
    for kind in WALLS:
        assert edge(kind, 0, 0) == edge(kind, 0, grid / 2 if kind == "half_wall" else grid) == end
        assert {z for x, z in edge(kind, 1, 0)} == {z for x, z in edge(kind, 1, height)}  # storey on storey
    assert edge("floor", 0, 0) == edge("floor", 0, grid) and edge("floor", 2, 0) == edge("floor", 2, grid)
    # The top of the stairs is the edge of the floor above.
    top = {point for point in edge("floor", 2, grid) if abs(point[1]) < 1e-5}
    for kind in ("stairs", "ramp"):
        assert {(x, round(y - height, 5) + 0.0) for x, y in edge(kind, 2, 0) if y > height - 1e-5} == top


def test_texture_has_its_scale_and_is_never_mirrored(built):
    for kind in ALL:
        points, uvs, normals = built.triangles(kind)
        first, second = points[:, 1] - points[:, 0], points[:, 2] - points[:, 0]
        (a, b), (c, d) = (uvs[:, 1] - uvs[:, 0]).T, (uvs[:, 2] - uvs[:, 0]).T
        area = a * d - b * c
        right = (first * d[:, None] - second * b[:, None]) / area[:, None]
        down = (second * a[:, None] - first * c[:, None]) / area[:, None]
        facing = across(points) / np.linalg.norm(across(points), axis=1)[:, None]
        flat = ((facing[:, None] * normals).sum(axis=2) > 0.999).all(axis=1)
        assert flat.sum() >= 4
        metres = 1 / built.repeats(kind)
        assert np.allclose(np.linalg.norm(right[flat], axis=1), metres, rtol=2e-3), kind
        assert np.allclose(np.linalg.norm(down[flat], axis=1), metres, rtol=2e-3), kind
        # Seen from outside, right and up are where they are in the picture: letters can be read.
        assert ((np.cross(right, -down) * normals[:, 0]).sum(axis=1) > 0).all(), kind
        # Upright on everything upright.
        upright = np.abs(normals[:, 0, 1]) < 1e-3
        assert (down[upright, 1] < -0.99 * metres).all(), kind


def in_the_world(built):
    """Every triangle of the sample building with the piece it belongs to, texture places and normals."""
    points, uvs, normals, owners, kinds = [], [], [], [], []
    for number, (name, turn, position) in enumerate(built.sample.places()):
        if name.endswith("_LOD0"):
            mesh = built.sample.meshes[name]
            points.append((mesh["POSITION"] @ turn.T + position)[mesh["triangles"]])
            uvs.append(mesh["TEXCOORD_0"][mesh["triangles"]])
            normals.append((mesh["NORMAL"] @ turn.T)[mesh["triangles"]])
            owners += [number] * len(mesh["triangles"])
            kinds += [name[4:-5]] * len(mesh["triangles"])
    return *map(np.concatenate, (points, uvs, normals)), np.array(owners), np.array(kinds)


def test_sample_uses_all_pieces_on_the_grid(built):
    places = built.sample.places()
    models = [place for place in places if place[0].endswith("_LOD0")]
    assert {name[4:-5] for name, _, _ in models} == set(ALL)
    assert len(places) - len(models) == sum(len(built.shapes(name[4:-5])) for name, _, _ in models)
    for name, turn, position in models:
        assert np.allclose(turn, turn.round(), atol=1e-5) and np.allclose(turn[1], [0, 1, 0], atol=1e-5)
        crossing = position - turn @ built.middle(name[4:-5])
        steps = crossing / [built.grid, built.height, built.grid]
        assert np.allclose(steps, steps.round(), atol=1e-5), name
    storeys = {round(position[1] / built.height) for _, _, position in models}
    assert storeys == {0, 1}
    # Both files have the same meshes, and every picture only once.
    for file in (built.sample, built.pieces):
        assert len(file.document["images"]) == 6 and len(file.document["materials"]) == 2
        assert len(file.document["meshes"]) == len(built.pieces.meshes)


def test_pattern_continues_from_piece_to_piece(built):
    """All over the building, the place in the texture follows from the place in the world alone."""
    points, uvs, normals, _, kinds = in_the_world(built)
    wall, floor = (built.repeats(kind) for kind in ("wall", "floor"))
    checked = set()
    for axis, other in ((2, 0), (0, 2)):
        distance = points[..., axis] - (points[..., axis] / built.grid).round() * built.grid
        flat = (np.abs(normals[..., axis]) > 0.999).all(axis=1)
        for kind in (*WALLS, "post"):
            depth = (built.post if kind == "post" else built.thickness) / 2
            chosen = flat & (kinds == kind) & (np.abs(np.abs(distance) - depth) < 1e-4).all(axis=1)
            # To the right for somebody who looks at it: -X at the back, -Z at the right side.
            sign = np.sign(normals[chosen][..., axis]) * (1 if axis == 2 else -1)
            up = points[chosen][..., 1] - storey_of(points[chosen], built.height)
            wanted = np.stack([points[chosen][..., other] * sign, -up], axis=-1) * wall
            off = uvs[chosen] - wanted
            assert np.abs(off - off.round()).max(initial=0) < 2e-3, kind
            checked |= {kind} if chosen.any() else set()
    assert checked == {*WALLS, "post"}
    chosen = (kinds == "floor") & (normals[..., 1] > 0.999).all(axis=1)
    off = uvs[chosen] - points[chosen][..., [0, 2]] * floor
    assert np.abs(off - off.round()).max() < 2e-3


def storey_of(points, height):
    """The ground of the storey that each triangle is in."""
    return np.floor(points[..., 1].mean(axis=1, keepdims=True) / height) * height


def turn(first, second):
    return first[0] * second[1] - first[1] * second[0]


def overlap(first, second):
    """The part that two flat triangles share, as its area and some points inside."""
    shape = [tuple(point) for point in first]
    if turn(second[1] - second[0], second[2] - second[0]) < 0:
        second = second[::-1]
    for start, end in zip(second, np.roll(second, -1, axis=0)):
        side = [turn(end - start, np.array(point) - start) for point in shape]
        clipped = []
        for number, point in enumerate(shape):
            before = number - 1
            if (side[number] > 0) != (side[before] > 0):
                share = side[before] / (side[before] - side[number])
                clipped.append(tuple(np.array(shape[before]) * (1 - share) + np.array(point) * share))
            if side[number] > 0:
                clipped.append(point)
        shape = clipped
        if not shape:
            return 0, []
    shape = np.array(shape)
    x, y = shape.T
    return abs((x * np.roll(y, 1) - y * np.roll(x, 1)).sum()) / 2, (shape + shape.mean(axis=0)) / 2


def is_hidden(point, solids):
    """Whether a point is inside of a piece."""
    return any(((point - corners) * facing).sum(axis=1).max() < 0 for corners, facing in solids)


def test_no_faces_of_the_sample_lie_in_each_other(built):
    """Two faces in the same plane that look to the same side would flicker, unless another piece
    stands in front of them."""
    solids = []
    for name, turn, position in built.sample.places():
        if "_COL_" in name:
            mesh = built.sample.meshes[name]
            faces = (mesh["POSITION"] @ turn.T + position)[mesh["triangles"]]
            solids.append((faces[:, 0], across(faces) / np.linalg.norm(across(faces), axis=1)[:, None]))
    points, _, _, owners, kinds = in_the_world(built)
    facing = across(points)
    facing /= np.linalg.norm(facing, axis=1, keepdims=True)
    offsets = (facing * points[:, 0]).sum(axis=1)
    planes = {}
    for number, key in enumerate(np.column_stack([facing.round(3), offsets.round(3)]) + 0.0):
        planes.setdefault(tuple(key.tolist()), []).append(number)
    pairs = 0
    for (*direction, offset), members in planes.items():
        axis = int(np.argmax(np.abs(direction)))
        flat = np.delete(points[members], axis, axis=2)
        low, high = flat.min(axis=1), flat.max(axis=1)
        for i, j in combinations(range(len(members)), 2):
            apart = (low[i] > high[j] - 1e-4).any() or (low[j] > high[i] - 1e-4).any()
            if apart or owners[members[i]] == owners[members[j]]:
                continue
            pairs += 1
            area, places = overlap(flat[i], flat[j])
            if area > 1e-4:
                normal = facing[members[i]]
                depths = (offsets[members[i]] - places @ np.delete(normal, axis)) / normal[axis]
                places = np.insert(places, axis, depths, axis=1) + normal * 2e-3
                names = kinds[members[i]], kinds[members[j]]
                assert all(is_hidden(place, solids) for place in places), (names, direction, places)
    assert pairs > 10


def test_pieces_stand_side_by_side(built):
    boxes = []
    for name, turn, position in built.pieces.places():
        if name.endswith("_LOD0"):
            assert np.allclose(turn, np.eye(3))
            low, high = bounds(built.pieces.meshes[name])
            boxes.append((low + position, high + position))
    assert len(boxes) == len(ALL)
    for (low, high), (other_low, other_high) in combinations(boxes, 2):
        assert max((other_low - high)[[0, 2]].max(), (low - other_high)[[0, 2]].max()) > 0.05


def test_material_and_files(usual, pictures):
    for file in (usual.pieces, usual.sample):
        names = [material["name"] for material in file.document["materials"]]
        for material in file.document["materials"]:
            surface = material["pbrMetallicRoughness"]
            assert "doubleSided" not in material and "normalTexture" in material
            assert material["occlusionTexture"]["index"] == surface["metallicRoughnessTexture"]["index"]
            assert surface.get("metallicFactor", 1) == surface.get("roughnessFactor", 1) == 1
        for name, mesh in file.meshes.items():
            if "_COL_" in name:
                assert mesh["material"] is None and "TEXCOORD_0" not in mesh
            else:
                expected = "hut_floor" if name[4:-5] in OF_FLOOR else "hut_wall"
                assert names[mesh["material"]] == expected and "TANGENT" not in mesh
        for role, suffix in (("base_color", "color"), ("normal", "normal"), ("orm", "orm")):
            for owner in ("wall", "floor"):
                assert file.pictures()[f"hut_{owner}_{suffix}"] == Path(pictures[f"{owner}_{role}"]).read_bytes()


@pytest.mark.parametrize("chosen", [["floor"], ["post"], ["half_wall"], ["stairs", "archway"], ["wall", "floor"]])
def test_any_choice_makes_a_sample(pictures, tmp_path, chosen):
    """Also with one material for everything."""
    without = {name: None for name in ("floor_base_color", "floor_normal", "floor_orm", "floor_size")}
    code, _, output = make(tmp_path, pictures, pieces=chosen, **without)
    assert code == 0
    for file in ("sample.glb", "pieces.glb"):
        glb = Glb(output / file, placed=True)
        assert {name[4:-5] for name in glb.meshes if name.endswith("_LOD0")} == set(chosen)
        assert [material["name"] for material in glb.document["materials"]] == ["hut_wall"]
        assert len(glb.document["images"]) == 3


@pytest.mark.parametrize(("changes", "expected"), [
    ({"grid": 1.0, "thickness": 0.4, "pieces": ["doorway"]}, "A doorway does not fit"),
    ({"height": 2.0, "thickness": 0.6, "pieces": ["archway"]}, "An archway does not fit"),
    ({"height": 2.0, "thickness": 0.6, "pieces": ["window"]}, "A window does not fit"),
    ({"grid": 1.0, "pieces": ["stairs"]}, "too steep"),
    ({"grid": 1.0, "thickness": 0.8, "pieces": ["wall"]}, "too thick"),
    ({"height": 0.0}, "more than 0 metres"),
    ({"grid": float("nan")}, "more than 0 metres"),
    ({"wall_size": 0.0}, "more than 0 metres"),
    ({"pieces": []}, "at least one"),
    ({"pieces": ["roof"]}, "at least one"),
])
def test_impossible_pieces_are_explained(pictures, tmp_path, changes, expected):
    code, messages, output = make(tmp_path, pictures, **changes)
    assert code == 1 and expected in messages[-1]["error"] and not list(output.iterdir())


def export(folder, built, profile):
    code, messages, output = run_tool(
        "export_pieces", folder,
        model=str(built.output / "pieces.glb"), name="old_inn", profile=profile, grid=built.grid,
    )
    assert code == 0, messages[-1]
    for path in output.iterdir():
        assert str(folder).encode() not in path.read_bytes(), "personal folder in the file"
    readme = (output / "README.txt").read_text()
    assert 3 <= len(readme.splitlines()) <= 9 and max(map(len, readme.splitlines())) < 125
    return output, readme


@needs_godot
def test_godot_imports_the_pieces(usual, tmp_path):
    output, readme = export(tmp_path / "export", usual, "godot")
    assert "steps of 3 m" in readme and "X, Y and Z" in readme and "47 degrees" in readme
    found = inspect_with_godot(output / "old_inn.glb", tmp_path)
    meshes = {mesh["name"]: mesh for mesh in found["meshes"]}
    assert set(meshes) == {f"old_inn_{kind}" for kind in ALL}
    places = {name: position for name, _, position in usual.pieces.places()}
    for kind in ALL:
        mesh = meshes[f"old_inn_{kind}"]
        low, high = bounds(usual.model(kind))
        shift = places[f"hut_{kind}_LOD0"]
        assert np.allclose(mesh["low"], low + shift, atol=1e-3) and np.allclose(mesh["high"], high + shift, atol=1e-3)
        assert all(mesh["textures"]) and mesh["metallic"] == mesh["roughness"] == 1 and mesh["culled"]
        # As children of their piece, a MeshLibrary finds them.
        bodies = [body for body in found["bodies"] if body["parent"] == mesh["name"]]
        assert len(bodies) == len(usual.shapes(kind))
        assert all(body["type"] == "ConvexPolygonShape3D" and body["points"] >= 6 for body in bodies)


def test_blender_file(usual, tmp_path):
    output, _ = export(tmp_path, usual, "blender")
    glb = Glb(output / "old_inn.glb", placed=True)
    assert {name for name in glb.meshes if "_COL_" not in name} == {f"old_inn_{kind}" for kind in ALL}
    assert len(glb.meshes) == len(usual.pieces.meshes) and len(glb.document["images"]) == 6


@pytest.mark.parametrize("profile", ["unity", "unreal"])
def test_fbx_files(usual, tmp_path, profile):
    output, readme = export(tmp_path, usual, profile)
    unity = profile == "unity"
    assert ("steps of 3 m" if unity else "steps of 300 cm") in readme
    prefix, scale = ("", 1) if unity else ("SM_", 100)
    names = {path.name for path in output.iterdir()}
    models = {f"{prefix}old_inn_{kind}.fbx" for kind in ALL}
    pictures = {f"old_inn_{role}_{map}.png" for role in ("wall", "floor") for map in ("BaseMap", "Normal", "MaskMap")}
    if not unity:
        pictures = {f"T_old_inn_{role}_{map}.png" for role in ("wall", "floor") for map in ("BC", "N", "ORM")}
    collisions = {f"old_inn_{kind}_collision.fbx" for kind in ALL} if unity else set()
    assert names == {"README.txt"} | models | pictures | collisions
    green = pixel(output / ("old_inn_wall_Normal.png" if unity else "T_old_inn_wall_N.png"))[1]
    assert green == (NORMAL[1] if unity else 255 - NORMAL[1])

    for kind in ("wall", "half_wall", "archway", "stairs"):
        settings, objects, geometry, _ = fbx_settings(output / f"{prefix}old_inn_{kind}.fbx")
        assert not any(objects.values()), "a piece has to stand on its pivot"
        assert settings["UnitScaleFactor"] == (100 if unity else 1)
        low, high = bounds(usual.model(kind))
        model = geometry[f"old_inn_{kind}_LOD0" if unity else f"SM_old_inn_{kind}"]
        expected = (low, high)
        if not unity:  # Z up, the front towards -Y
            expected = [low[0], -high[2], low[1]], [high[0], -low[2], high[1]]
        assert np.allclose(model.min(axis=0), np.array(expected[0]) * scale, atol=1e-3 * scale)
        assert np.allclose(model.max(axis=0), np.array(expected[1]) * scale, atol=1e-3 * scale)

        things = load_fbx(output / f"{prefix}old_inn_{kind}.fbx")
        linked = {Path(image.filepath).name for image in bpy.data.images}
        role = "floor" if kind == "stairs" else "wall"
        assert linked == {name for name in pictures if role in name and not re.search("MaskMap|ORM", name)}
        if unity:
            things = load_fbx(output / f"old_inn_{kind}_collision.fbx")
        pattern = rf"old_inn_{kind}_COL_\d\d" if unity else rf"UCX_SM_old_inn_{kind}_\d\d"
        shapes = [thing for name, thing in things.items() if re.fullmatch(pattern, name)]
        assert len(shapes) == len(usual.shapes(kind))
        assert max(corners(shape)[1][2] for shape in shapes) == pytest.approx(3, abs=1e-3)


def test_other_models_are_explained(usual, ball, tmp_path):
    code, messages, _ = run_tool("export_pieces", tmp_path, model=str(ball), name="inn", profile="godot", grid=3.0)
    assert code == 1 and "no building pieces" in messages[-1]["error"]
