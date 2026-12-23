import re
from pathlib import Path

import bpy
import numpy as np
import pytest
from conftest import (
    COLOUR, NORMAL, ORM, REAL_MODEL, RELIEFS, Glb, assert_convex, bounds, bumpy_ball, corners, fbx_settings,
    inspect_with_godot, load_fbx, needs_godot, pixel, prepare, read_picture, run_tool, share_of_bumps,
)

# The ball is 2 m high, and its nose reaches 1.6 m from the pivot in the middle of the ball.
HEIGHT, FRONT, SIDE = 2.0, 1.6, 1.0
LEVELS = 3


@pytest.fixture(scope="module")
def prepared(ball, tmp_path_factory):
    request = {"pivot": "keep", "triangles": 1000, "levels": LEVELS, "collision": "pieces", "pieces": 3}
    _, _, output = prepare(tmp_path_factory.mktemp("prepared"), ball, **request)
    return output / "model.glb"


def export(folder, model, profile):
    code, messages, output = run_tool("export", folder, model=str(model), name="old_barrel", profile=profile)
    assert code == 0, messages[-1]
    for path in output.iterdir():
        assert str(Path.home()).encode() not in path.read_bytes(), "personal folder in the file"
    readme = output / "README.txt"
    assert not readme.exists() or 3 <= len(readme.read_text().splitlines()) <= 6
    return output


def assert_ball(thing):
    low, high = corners(thing)
    assert np.allclose(low, [-SIDE, -FRONT, -HEIGHT / 2], atol=0.05)
    assert np.allclose(high, [SIDE, SIDE, HEIGHT / 2], atol=0.05)
    uv = np.empty(len(thing.data.loops) * 2)
    thing.data.uv_layers.active.data.foreach_get("uv", uv)
    assert uv.min() >= 0 and uv.max() <= 1 and np.ptp(uv) > 0.9


def assert_shape(thing):
    mesh = thing.data
    triangles = np.array([list(face.vertices) for face in mesh.polygons])
    assert_convex(np.array([vertex.co for vertex in mesh.vertices]), triangles, np.ptp(corners(thing)))


def test_godot(prepared, tmp_path):
    output = export(tmp_path, prepared, "godot")
    assert [path.name for path in output.iterdir()] == ["old_barrel.glb"]
    glb = Glb(output / "old_barrel.glb")
    names = sorted(glb.meshes)
    assert names[0] == "old_barrel" and len(names) > 1
    assert all(re.fullmatch(r"old_barrel_COL_\d\d-convcolonly", name) for name in names[1:])
    low, high = bounds(glb.meshes["old_barrel"])
    assert np.allclose(low, [-SIDE, -HEIGHT / 2, -SIDE], atol=0.05)
    assert np.allclose(high, [SIDE, HEIGHT / 2, FRONT], atol=0.05)


@needs_godot
def test_godot_imports_the_file(prepared, tmp_path):
    output = export(tmp_path / "export", prepared, "godot")
    found = inspect_with_godot(output / "old_barrel.glb", tmp_path)

    (mesh,) = found["meshes"]
    assert mesh["name"] == "old_barrel" and mesh["surfaces"] == 1
    assert np.allclose(mesh["low"], [-SIDE, -HEIGHT / 2, -SIDE], atol=0.05)
    assert np.allclose(mesh["high"], [SIDE, HEIGHT / 2, FRONT], atol=0.05)
    assert all(mesh["textures"]) and mesh["metallic"] == mesh["roughness"] == 1 and mesh["culled"]
    assert mesh["levels"] > 0  # Godot's own levels of detail
    assert found["bodies"] and {body["type"] for body in found["bodies"]} == {"ConvexPolygonShape3D"}
    assert all(4 <= body["points"] <= 64 for body in found["bodies"])


def test_blender(prepared, tmp_path):
    output = export(tmp_path, prepared, "blender")
    glb = Glb(output / "old_barrel.glb")
    assert "extensionsUsed" not in glb.document
    assert len(glb.levels()) == LEVELS and glb.shapes()
    source = Glb(prepared)
    for number in range(LEVELS):
        triangles = [len(file["triangles"]) for file in (glb.levels()[number], source.levels()[number])]
        assert triangles[0] == triangles[1]


def test_unity(prepared, tmp_path):
    output = export(tmp_path, prepared, "unity")
    names = ["README.txt", "old_barrel.fbx", "old_barrel_BaseMap.png", "old_barrel_MaskMap.png"]
    assert sorted(path.name for path in output.iterdir()) == [*names, "old_barrel_Normal.png", "old_barrel_collision.fbx"]

    settings, models, geometry, _ = fbx_settings(output / "old_barrel.fbx")
    assert settings["UnitScaleFactor"] == 100  # one unit is a metre
    assert (settings["UpAxis"], settings["UpAxisSign"]) == (1, 1)
    assert sorted(models) == [f"old_barrel_LOD{number}" for number in range(LEVELS)]
    assert not any(models.values()), "rotation or scale left on an object"
    assert np.allclose(geometry["old_barrel_LOD0"].max(axis=0), [SIDE, HEIGHT / 2, FRONT], atol=0.05)

    things = load_fbx(output / "old_barrel.fbx")
    for number in range(LEVELS):
        assert_ball(things[f"old_barrel_LOD{number}"])
    linked = {Path(image.filepath).name for image in bpy.data.images}
    assert linked == {"old_barrel_BaseMap.png", "old_barrel_Normal.png"}

    assert pixel(output / "old_barrel_BaseMap.png")[:3] == list(COLOUR)
    assert pixel(output / "old_barrel_Normal.png")[:3] == list(NORMAL)
    occlusion, roughness, metallic = ORM
    assert pixel(output / "old_barrel_MaskMap.png") == [metallic, occlusion, 0, 255 - roughness]

    assert not any(fbx_settings(output / "old_barrel_collision.fbx")[1].values())
    shapes = load_fbx(output / "old_barrel_collision.fbx")
    assert shapes
    for name, shape in shapes.items():
        assert re.fullmatch(r"old_barrel_COL_\d\d", name)
        assert_shape(shape)


def test_unreal(prepared, tmp_path):
    output = export(tmp_path, prepared, "unreal")
    pictures = [f"T_old_barrel_{suffix}.png" for suffix in ("BC", "N", "ORM")]
    assert sorted(path.name for path in output.iterdir()) == ["README.txt", "SM_old_barrel.fbx", *pictures]

    settings, models, geometry, attributes = fbx_settings(output / "SM_old_barrel.fbx")
    assert settings["UnitScaleFactor"] == 1  # one unit is a centimetre
    axes = [settings[name] for name in ("UpAxis", "UpAxisSign", "FrontAxis", "FrontAxisSign")]
    assert axes == [2, 1, 1, -1]  # what Unreal converts to, so it has nothing to do
    assert not any(models.values()), "rotation or scale left on an object"
    assert np.ptp(geometry["SM_old_barrel"][:, 2]) == pytest.approx(HEIGHT * 100, abs=0.01)
    assert attributes == {"LODGroup_old_barrel": "LodGroup"}
    assert "LODGroup_old_barrel" not in geometry

    things = load_fbx(output / "SM_old_barrel.fbx")
    levels = ["SM_old_barrel", *(f"SM_old_barrel_LOD{number}" for number in range(1, LEVELS))]
    for name in levels:
        assert things[name].parent.name == "LODGroup_old_barrel"
        assert_ball(things[name])
    shapes = {name: thing for name, thing in things.items() if name.startswith("UCX_")}
    assert sorted(shapes) == [f"UCX_SM_old_barrel_{number:02}" for number in range(len(shapes))] and shapes
    for shape in shapes.values():
        assert shape.parent is None
        assert_shape(shape)
    assert {Path(image.filepath).name for image in bpy.data.images} == set(pictures[:2])

    assert pixel(output / pictures[0])[:3] == list(COLOUR)
    assert pixel(output / pictures[1])[:3] == [NORMAL[0], 255 - NORMAL[1], NORMAL[2]]
    assert pixel(output / pictures[2])[:3] == list(ORM)


@pytest.fixture(scope="module", params=RELIEFS)
def bumpy(request, tmp_path_factory):
    folder = tmp_path_factory.mktemp("bumpy")
    model = bumpy_ball(folder / "bumpy.glb", request.param)
    _, _, output = prepare(folder / "prepared", model, pivot="keep", levels=2)
    return output / "model.glb"


@pytest.mark.parametrize("profile", ["godot", "blender"])
def test_bumps_stay_bumps_in_glb(bumpy, tmp_path, profile):
    glb = Glb(export(tmp_path, bumpy, profile) / "old_barrel.glb")
    (tmp_path / "normal.png").write_bytes(next(data for name, data in glb.pictures().items() if "normal" in name))
    picture = read_picture(tmp_path / "normal.png")
    for mesh in glb.meshes.values():
        assert "TANGENT" not in mesh
        assert share_of_bumps(mesh["POSITION"], mesh["TEXCOORD_0"], mesh["triangles"], picture) > 0.95


@pytest.mark.parametrize(("profile", "picture", "green_up"), [
    ("unity", "old_barrel_Normal.png", True),
    ("unreal", "T_old_barrel_N.png", False),
])
def test_bumps_stay_bumps_in_fbx(bumpy, tmp_path, profile, picture, green_up):
    output = export(tmp_path, bumpy, profile)
    things = load_fbx(next(output.glob("*.fbx")))
    levels = [thing for thing in things.values() if thing.type == "MESH"]
    assert len(levels) == 2
    picture = read_picture(output / picture)
    for level in levels:
        mesh = level.data
        points = np.array([vertex.co for vertex in mesh.vertices])[[loop.vertex_index for loop in mesh.loops]]
        uvs = np.array([place.uv for place in mesh.uv_layers.active.data]) * [1, -1] + [0, 1]
        triangles = np.array([list(face.loop_indices) for face in mesh.polygons])
        points = points @ np.array(level.matrix_world)[:3, :3].T
        assert share_of_bumps(points, uvs, triangles, picture, green_up) > 0.95


@needs_godot
def test_godot_shows_bumps(bumpy, tmp_path):
    """With the tangents that Godot itself computes."""
    output = export(tmp_path / "export", bumpy, "godot")
    (mesh,) = inspect_with_godot(output / "old_barrel.glb", tmp_path)["meshes"]
    assert mesh["bumps"] > 0.95


@pytest.mark.parametrize("profile", ["godot", "unity", "unreal", "blender"])
def test_single_level_without_collision(ball, tmp_path, profile):
    _, _, output = prepare(tmp_path / "prepared", ball, levels=1)
    files = {path.name for path in export(tmp_path / "export", output / "model.glb", profile).iterdir()}
    assert "old_barrel_collision.fbx" not in files
    if profile == "unreal":
        assert not fbx_settings(tmp_path / "export/output/SM_old_barrel.fbx")[3]


def test_unprepared_model_is_explained(ball, tmp_path):
    code, messages, _ = run_tool("export", tmp_path, model=str(ball), name="ball", profile="godot")
    assert code == 1 and "Make it ready first" in messages[-1]["error"]


@pytest.mark.skipif(not REAL_MODEL.exists(), reason="scripts/feasibility.py has not been run")
@pytest.mark.parametrize("profile", ["unity", "unreal"])
def test_real_model(tmp_path, profile):
    _, _, output = prepare(tmp_path / "prepared", REAL_MODEL, size=1, triangles=5000, collision="hull")
    source = Glb(output / "model.glb").levels()
    folder = export(tmp_path / "export", output / "model.glb", profile)
    things = load_fbx(next(folder.glob("*barrel.fbx")))
    levels = [thing for name, thing in sorted(things.items()) if thing.type == "MESH" and not name.startswith("UCX_")]
    assert [len(level.data.polygons) for level in levels] == [len(level["triangles"]) for level in source]
    for level in levels:
        low, high = corners(level)
        assert high[2] - low[2] == pytest.approx(1, abs=0.01) and low[2] == pytest.approx(0, abs=0.01)
