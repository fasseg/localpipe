import json
import math
import struct

import numpy as np
import pytest
from conftest import (
    REAL_MODEL, RELIEFS, SECRET, Glb, assert_convex, bounds, bumpy_ball, directions, prepare, read_picture,
    share_of_bumps,
)

real_model = pytest.mark.skipif(not REAL_MODEL.exists(), reason="scripts/feasibility.py has not been run")


def test_size_pivot_and_levels(ball, tmp_path):
    code, _, output = prepare(tmp_path, ball)
    assert code == 0
    glb = Glb(output / "model.glb")
    assert sorted(glb.meshes) == ["thing_LOD0", "thing_LOD1", "thing_LOD2", "thing_LOD3"]
    low, high = bounds(glb.meshes["thing_LOD0"])
    assert low[1] == pytest.approx(0, abs=1e-6) and high[1] == pytest.approx(2, abs=1e-6)
    assert np.allclose((low + high)[[0, 2]], 0, atol=1e-6)
    counts = [len(level["triangles"]) for level in glb.levels()]
    assert counts[0] <= 1000
    for before, after in zip(counts, counts[1:]):
        assert before * 0.4 < after <= before / 2
    _check_levels(glb, 2)


def _check_levels(glb, size):
    assert len(glb.document["materials"]) == 1 and len(glb.document["images"]) == 3
    material = glb.document["materials"][0]
    assert "doubleSided" not in material  # the model is closed
    assert material["occlusionTexture"]["index"] == material["pbrMetallicRoughness"]["metallicRoughnessTexture"]["index"]
    first_low, first_high = bounds(glb.levels()[0])
    for level in glb.levels():
        assert level["material"] == 0
        assert level["TEXCOORD_0"].min() >= 0 and level["TEXCOORD_0"].max() <= 1
        assert np.allclose(np.linalg.norm(level["NORMAL"], axis=1), 1, atol=1e-3)
        low, high = bounds(level)
        assert np.allclose(low, first_low, atol=size * 0.03) and np.allclose(high, first_high, atol=size * 0.03)
        # No holes: every edge has a partner, once vertices are joined across texture seams.
        _, index = np.unique(level["POSITION"], axis=0, return_inverse=True)
        corners = index.reshape(-1)[level["triangles"]]
        edges = np.sort(np.concatenate([corners[:, [0, 1]], corners[:, [1, 2]], corners[:, [2, 0]]]), axis=1)
        assert (np.unique(edges, axis=0, return_counts=True)[1] % 2 == 0).all()
        # The normals agree with the faces almost everywhere.
        a, b, c = (level["POSITION"][level["triangles"][:, corner]] for corner in range(3))
        facing = (np.cross(b - a, c - a) * level["NORMAL"][level["triangles"]].mean(axis=1)).sum(axis=1)
        assert (facing > 0).mean() > 0.97


def test_metadata_is_gone_and_pictures_are_untouched(ball, tmp_path):
    assert SECRET.encode() in ball.read_bytes()
    _, _, output = prepare(tmp_path, ball, levels=1)
    assert SECRET.encode() not in (output / "model.glb").read_bytes()
    pictures = Glb(output / "model.glb").pictures()
    assert sorted(pictures) == ["thing_color", "thing_normal", "thing_orm"]
    assert all(picture in ball.read_bytes() for picture in pictures.values())


@pytest.mark.parametrize("relief", RELIEFS)
def test_bumps_stay_bumps(tmp_path, relief):
    model = bumpy_ball(tmp_path / "bumpy.glb", relief)
    _, _, output = prepare(tmp_path / "prepared", model, pivot="keep", triangles=4000)
    glb = Glb(output / "model.glb")
    normal = glb.pictures()["thing_normal"]
    assert (normal in model.read_bytes()) == (relief != "green down")  # a correct picture stays as it is
    (tmp_path / "normal.png").write_bytes(normal)
    picture = read_picture(tmp_path / "normal.png")
    assert len(glb.levels()) == 4
    for level in glb.levels():
        assert "TANGENT" not in level  # it would overrule the picture
        assert share_of_bumps(level["POSITION"], level["TEXCOORD_0"], level["triangles"], picture) > 0.95


def test_normals_of_all_levels_fit_the_normal_map(ball, tmp_path):
    """The map was made for the normals of the source, which are known at every place of the texture."""
    _, _, output = prepare(tmp_path, ball, triangles=400, levels=3)
    for level in Glb(output / "model.glb").levels():
        normals = level["NORMAL"][level["triangles"]].mean(axis=1)
        expected = directions(level["TEXCOORD_0"][level["triangles"]].mean(axis=1))
        cosine = (normals * expected).sum(axis=1) / np.linalg.norm(normals, axis=1)
        assert np.degrees(np.arccos(cosine.clip(-1, 1))).mean() < 3


@pytest.mark.parametrize(("turn", "axis", "sign"), [(0, 2, 1), (90, 0, 1), (180, 2, -1), (-90, 0, -1), (450, 0, 1)])
def test_turn_is_counter_clockwise_from_above(ball, tmp_path, turn, axis, sign):
    _, _, output = prepare(tmp_path, ball, turn=turn, pivot="keep", levels=1)
    low, high = bounds(Glb(output / "model.glb").meshes["thing_LOD0"])
    # The nose sticks out 0.8 of 1.0 in front of the middle and only there.
    front, back = (high, -low) if sign > 0 else (-low, high)
    assert front[axis] == pytest.approx(1.6, abs=0.02) and back[axis] == pytest.approx(1, abs=0.02)


@pytest.mark.parametrize(("tilt", "turn", "nose"), [
    (90, 0, (0, -1, 0)),  # the top comes to the front, so the front goes down
    (-90, 0, (0, 1, 0)),
    (30, 0, (0, -0.5, 0.866)),
    (30, 90, (0.866, -0.5, 0)),  # the tilt comes first
])
def test_tilt_moves_the_top_to_the_front(ball, tmp_path, tilt, turn, nose):
    _, _, output = prepare(
        tmp_path, ball, tilt=tilt, turn=turn, pivot="keep", size=1.3, size_axis="longest", levels=1, triangles=100_000
    )
    level = Glb(output / "model.glb").meshes["thing_LOD0"]
    distance = np.linalg.norm(level["POSITION"], axis=1)
    tip = level["POSITION"][distance.argmax()] / distance.max()
    assert np.allclose(tip, nose, atol=0.02)
    # Away from the nose, the normals of a ball point away from its middle.
    around = level["POSITION"] / distance[:, None]
    round_part = around @ tip < 0
    assert ((around * level["NORMAL"]).sum(axis=1)[round_part] > 0.99).all()


def test_the_rotation_in_the_file_counts(ball, tmp_path):
    """The app straightens some models with it before they come here."""
    content = ball.read_bytes()
    length = struct.unpack_from("<I", content, 12)[0]
    document = json.loads(content[20 : 20 + length])
    document["nodes"][0]["rotation"] = [math.sqrt(0.5), 0, 0, math.sqrt(0.5)]
    text = json.dumps(document).encode()
    text += b" " * (-len(text) % 4)
    rest = content[20 + length :]
    rotated = tmp_path / "rotated.glb"
    rotated.write_bytes(struct.pack("<4s4I", b"glTF", 2, 20 + len(text) + len(rest), len(text), 0x4E4F534A) + text + rest)
    levels = [
        Glb(prepare(tmp_path / name, model, tilt=tilt, pivot="keep", levels=1)[2] / "model.glb").meshes["thing_LOD0"]
        for name, model, tilt in (("node", rotated, 0), ("tilt", ball, 90))
    ]
    for low_or_high in zip(*map(bounds, levels)):
        assert np.allclose(*low_or_high, atol=0.02)
    for level in levels:
        away = level["POSITION"][level["POSITION"][:, 1] > 0]
        normals = level["NORMAL"][level["POSITION"][:, 1] > 0]
        assert ((away * normals).sum(axis=1) / np.linalg.norm(away, axis=1) > 0.95).all()


def test_crumbs_disappear(ball, tmp_path):
    _, _, output = prepare(tmp_path, ball, pivot="keep", triangles=100_000, levels=1)
    glb = Glb(output / "model.glb")
    assert bounds(glb.meshes["thing_LOD0"])[1][0] == pytest.approx(1, abs=0.01)  # the crumb was at 1.4
    assert len(glb.meshes["thing_LOD0"]["triangles"]) == 32 * 64 * 2 - 2 * 64


def test_centre_pivot_and_longest_side(ball, tmp_path):
    _, _, output = prepare(tmp_path, ball, pivot="center", size=0.35, size_axis="longest")
    low, high = bounds(Glb(output / "model.glb").meshes["thing_LOD0"])
    assert np.allclose(low + high, 0, atol=1e-6)
    assert (high - low).max() == pytest.approx(0.35, abs=1e-6)


@pytest.mark.parametrize("kind", ["box", "hull", "pieces"])
def test_collision_is_convex_and_fits(ball, tmp_path, kind):
    code, _, output = prepare(tmp_path, ball, collision=kind)
    assert code == 0
    glb = Glb(output / "model.glb")
    shapes = glb.shapes()
    assert len(shapes) == 1 if kind != "pieces" else 1 <= len(shapes) <= 4
    for number, shape in enumerate(shapes):
        assert glb.meshes[f"thing_COL_{number:02}"] is shape
        assert shape["material"] is None and "TEXCOORD_0" not in shape
        assert len(shape["POSITION"]) <= 64
        assert_convex(shape["POSITION"], shape["triangles"], 2)
    low, high = bounds(glb.meshes["thing_LOD0"])
    all_points = np.concatenate([shape["POSITION"] for shape in shapes])
    tolerance = 1e-5 if kind == "box" else 0.05
    assert np.allclose(all_points.min(axis=0), low, atol=tolerance)
    assert np.allclose(all_points.max(axis=0), high, atol=tolerance)


def test_equal_input_gives_equal_output(ball, tmp_path):
    results = [prepare(tmp_path / name, ball, collision="pieces")[2] / "model.glb" for name in ("first", "second")]
    assert results[0].read_bytes() == results[1].read_bytes()


@pytest.mark.parametrize(
    "changes",
    [
        {"triangles": 0},
        {"triangles": -5, "levels": 0, "collision": "pieces", "pieces": 0},
        {"triangles": 10**9, "levels": 99},
        {"size": 1e30},
        {"size": 1e-30, "collision": "hull"},
        {"turn": 123456789},
    ],
)
def test_silly_values_are_clamped(ball, tmp_path, changes):
    code, _, output = prepare(tmp_path, ball, **changes)
    assert code == 0
    glb = Glb(output / "model.glb")
    assert 1 <= len(glb.levels()) <= 4
    for mesh in glb.meshes.values():
        assert len(mesh["triangles"]) and np.isfinite(mesh["POSITION"]).all()


@pytest.mark.parametrize("size", [0, -1, float("nan"), float("inf")])
def test_impossible_size_is_explained(ball, tmp_path, size):
    code, messages, output = prepare(tmp_path, ball, size=size)
    assert code == 1 and "metres" in messages[-1]["error"] and messages[-1]["detail"]
    assert not list(output.iterdir())


def test_unreadable_model_is_explained(tmp_path):
    broken = tmp_path / "broken.glb"
    broken.write_bytes(b"not a model")
    for number, model in enumerate([broken, tmp_path / "missing.glb"]):
        code, messages, _ = prepare(tmp_path / str(number), model)
        assert code == 1
        assert messages[-1]["error"].startswith("The 3D model could not be opened.")


@real_model
def test_real_model(tmp_path):
    code, _, output = prepare(tmp_path, REAL_MODEL, size=0.6, triangles=20_000, collision="pieces", pieces=8)
    assert code == 0
    glb = Glb(output / "model.glb")
    counts = [len(level["triangles"]) for level in glb.levels()]
    assert 19_900 <= counts[0] <= 20_000 and len(counts) == 4 and counts[3] <= 2500
    _check_levels(glb, 0.93)
    assert 2 <= len(glb.shapes()) <= 8
    for shape in glb.shapes():
        assert_convex(shape["POSITION"], shape["triangles"], 0.6)


@pytest.mark.parametrize(("size", "grid", "expected"), [
    # The ball is 1 wide, 1 high and 1.3 deep, times the size.
    (2.0, 1.0, [2, 2, 3]),  # 2.6 becomes 3
    (0.9, 1.0, [1, 1, 1]),  # 1.17 becomes 1
    (0.7, 1.0, [0.7, 0.7, 1]),  # 0.7 would change by more than a quarter, 0.91 does not
    (2.0, 0.0, [2, 2, 2.6]),
])
@pytest.mark.parametrize("pivot", ["corner", "bottom"])
def test_fits_to_a_grid(ball, tmp_path, size, grid, expected, pivot):
    _, _, output = prepare(tmp_path, ball, size=size, grid=grid, pivot=pivot, levels=2, collision="box", triangles=4000)
    glb = Glb(output / "model.glb")
    low, high = bounds(glb.meshes["thing_LOD0"])
    assert np.allclose(high - low, expected, atol=0.02)
    start = [0, 0, 0] if pivot == "corner" else [-(high - low)[0] / 2, 0, -(high - low)[2] / 2]
    assert np.allclose(low, start, atol=1e-5)
    if grid:
        whole = np.array(expected) % 1 == 0
        assert np.allclose((high - low)[whole], np.array(expected)[whole], atol=1e-5)
    shape_low, shape_high = bounds(glb.meshes["thing_COL_00"])
    assert np.allclose(shape_low, low, atol=1e-5) and np.allclose(shape_high, high, atol=1e-5)
    assert np.allclose(bounds(glb.meshes["thing_LOD1"])[1], high, atol=0.05)


def test_normals_follow_when_a_model_is_stretched(ball, tmp_path):
    """On a stretched ball they still stand upright on the surface. Not on its nose, where they never did."""
    _, _, output = prepare(tmp_path, ball, size=0.8, grid=1.0, levels=1, triangles=4000, turn=0)
    level = Glb(output / "model.glb").meshes["thing_LOD0"]
    a, b, c = (level["POSITION"][level["triangles"][:, corner]].astype(float) for corner in range(3))
    facing = np.cross(b - a, c - a)
    normals = level["NORMAL"][level["triangles"]].mean(axis=1)
    cosine = (facing * normals).sum(axis=1) / np.linalg.norm(facing, axis=1) / np.linalg.norm(normals, axis=1)
    assert np.median(np.degrees(np.arccos(cosine.clip(-1, 1)))) < 2


@pytest.mark.parametrize("grid", [-1, float("nan")])
def test_impossible_grid_is_explained(ball, tmp_path, grid):
    code, messages, _ = prepare(tmp_path, ball, grid=grid)
    assert code == 1 and "metres" in messages[-1]["error"]
