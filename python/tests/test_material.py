import re
import struct
import zlib

import bpy
import numpy as np
import pytest
import relief
from conftest import SECRET, needs_godot, read_picture, run_godot, run_tool

SIDE = 32
DEPTH, SIZE = 0.05, 2.0
OUTPUTS = ["base_color.png", "normal.png", "orm.png", "height.png"]


def png(path, pixels, note=""):
    """Rows from top to bottom, 8 or 16 bits, one or three values per pixel, and a text as the engine
    writes it."""
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    pixels = np.asarray(pixels)
    kind = 2 if pixels.ndim == 3 else 0
    header = struct.pack(">IIBBBBB", pixels.shape[1], pixels.shape[0], pixels.dtype.itemsize * 8, kind, 0, 0, 0)
    rows = b"".join(b"\0" + row.astype(pixels.dtype.newbyteorder(">")).tobytes() for row in pixels)
    text = chunk(b"tEXt", b"prompt\0" + note.encode()) if note else b""
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + text + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")
    )
    return str(path)


def surface(side, depth=DEPTH, size=SIZE):
    """Heights from 0 to 1 of a wavy surface that repeats, and its true normals with green up, both
    with rows from top to bottom."""
    y, x = np.meshgrid(*[np.arange(side) / side * 2 * np.pi] * 2, indexing="ij")
    height = 0.5 + 0.3 * np.sin(2 * x + 1) * np.cos(y) + 0.2 * np.sin(3 * y)
    right = 0.6 * np.cos(2 * x + 1) * np.cos(y)
    down = -0.3 * np.sin(2 * x + 1) * np.sin(y) + 0.6 * np.cos(3 * y)
    slope = depth / size * 2 * np.pi
    normal = np.stack([-right * slope, down * slope, np.ones_like(x)], axis=-1)
    return height, normal / np.linalg.norm(normal, axis=-1, keepdims=True)


def bytes_of(values):
    return np.round(values * 255).astype(np.uint8)


@pytest.fixture(scope="module")
def maps(tmp_path_factory):
    """All maps differ from pixel to pixel, so that no test passes by accident."""
    folder = tmp_path_factory.mktemp("maps")
    random = np.random.default_rng(1)
    height, normal = surface(SIDE)
    colour = random.integers(0, 256, (SIDE, SIDE, 3), np.uint8)
    colour[::2] = colour[::2, :, :1]  # every other row is grey
    return {
        "base_color": png(folder / "base_color.png", colour, SECRET),
        "normal": png(folder / "normal.png", bytes_of(normal * 0.5 + 0.5), SECRET),
        "height": png(folder / "height.png", np.round(height * 65535).astype(np.uint16), SECRET),
        "roughness": png(folder / "roughness.png", random.integers(0, 256, (SIDE, SIDE, 3), np.uint8)),
        "occlusion": png(folder / "occlusion.png", random.integers(0, 256, (SIDE, SIDE), np.uint8)),
    }


def finish(folder, maps, **changes):
    request = {**maps, "name": "wall", "size": SIZE, "relief": 1.0, "gloss": 0.0, "metal": "none", **changes}
    code, messages, output = run_tool("finish_material", folder, **request)
    if code == 0:
        assert messages[-1]["files"] == OUTPUTS
    return code, messages, output


@pytest.mark.parametrize(("strength", "gloss", "metal"), [
    (1.0, 0.0, "none"), (0.4, 0.6, "all"), (2.5, -0.3, "grey_parts"),
])
def test_the_settings_do_what_the_preview_shows(maps, tmp_path, strength, gloss, metal):
    """The formulas of `Look` and `Metal`, pixel by pixel."""
    _, _, output = finish(tmp_path, maps, relief=strength, gloss=gloss, metal=metal)
    source = {name: read_picture(path) for name, path in maps.items()}

    assert np.array_equal(read_picture(output / "base_color.png"), source["base_color"])

    lean = source["normal"][..., :3].astype(float) * 2 - 1
    lean[..., :2] *= strength
    lean /= np.linalg.norm(lean, axis=-1, keepdims=True)
    assert np.abs(read_picture(output / "normal.png")[..., :3] * 2 - 1 - lean).max() < 0.01

    orm = read_picture(output / "orm.png")
    rough = source["roughness"][..., 0].astype(float)
    rough = rough * (1 - gloss) if gloss > 0 else rough + (1 - rough) * -gloss
    assert np.abs(orm[..., 0] - source["occlusion"][..., 0]).max() < 1e-6
    assert np.abs(orm[..., 1] - rough).max() < 0.51 / 255
    high, low = source["base_color"][..., :3].max(-1), source["base_color"][..., :3].min(-1)
    step = (((high - low) / np.maximum(high, 0.05) - 0.2) / 0.25).clip(0, 1)
    expected = {"none": 0 * high, "all": 0 * high + 1, "grey_parts": 1 - step**2 * (3 - 2 * step)}[metal]
    assert np.abs(orm[..., 2] - expected).max() < 0.51 / 255


def test_nothing_is_lost_or_told(maps, tmp_path):
    _, _, output = finish(tmp_path, maps)
    for name in ("base_color", "normal", "height"):
        assert SECRET.encode() in open(maps[name], "rb").read()
        assert np.array_equal(read_picture(output / f"{name}.png"), read_picture(maps[name]))
    assert not any(SECRET.encode() in path.read_bytes() for path in output.iterdir())
    header = (output / "height.png").read_bytes()[24:26]
    assert tuple(header) == (16, 0)  # bits, grey
    heights = read_picture(output / "height.png")[..., 0]
    assert np.array_equal(np.round(heights * 65535), np.round(surface(SIDE)[0] * 65535))


def test_edges_still_fit(maps, tmp_path):
    """Moved around the edge, everything comes out the same: no pixel depends on where it is."""
    settings = {"relief": 1.7, "gloss": 0.2, "metal": "grey_parts"}
    moved = {}
    for name, path in maps.items():
        pixels = read_picture(path)[..., :3]
        full = 65535 if name == "height" else 255
        pixels = np.round(np.roll(pixels, (5, 9), (0, 1)) * full).astype(np.uint16 if name == "height" else np.uint8)
        moved[name] = png(tmp_path / f"{name}.png", pixels[..., 0] if name == "height" else pixels)
    _, _, first = finish(tmp_path / "first", maps, **settings)
    _, _, second = finish(tmp_path / "second", moved, **settings)
    for name in OUTPUTS:
        assert np.array_equal(np.roll(read_picture(first / name), (5, 9), (0, 1)), read_picture(second / name)), name


def test_other_forms_of_height_get_16_bits(maps, tmp_path):
    grey = np.arange(SIDE * SIDE, dtype=np.uint32).reshape(SIDE, SIDE) % 256
    height = png(tmp_path / "height.png", np.repeat(grey[..., None], 3, axis=-1).astype(np.uint8))
    _, _, output = finish(tmp_path, {**maps, "height": height})
    assert tuple((output / "height.png").read_bytes()[24:26]) == (16, 0)
    assert np.allclose(read_picture(output / "height.png")[..., 0] * 255, grey, atol=1e-3)


def test_unusable_maps_are_explained(maps, tmp_path):
    small = png(tmp_path / "small.png", np.zeros((8, 8), np.uint8))
    broken = tmp_path / "broken.png"
    broken.write_bytes(b"not a picture")
    for number, (name, path) in enumerate([
        ("roughness", small), ("normal", str(broken)), ("height", str(broken)),
        ("base_color", str(tmp_path / "gone.png")),
    ]):
        code, messages, output = finish(tmp_path / str(number), {**maps, name: path})
        assert code == 1 and "again" in messages[-1]["error"] and not list(output.iterdir())


@pytest.mark.parametrize(("depth", "size"), [(0.05, 2.0), (0.004, 0.5), (0.3, 3.0)])
def test_depth_of_a_known_surface(depth, size):
    height, normal = (values[::-1] for values in surface(256, depth, size))
    assert relief.depth(height, normal * 0.5 + 0.5, size) == pytest.approx(depth, rel=0.02)
    # As it comes from a file: 8 bits and noise in both.
    random = np.random.default_rng(1)
    noisy = np.round((normal * 0.5 + 0.5 + random.normal(0, 0.01, normal.shape)).clip(0, 1) * 255) / 255
    assert relief.depth(height + random.normal(0, 0.002, height.shape), noisy, size) == pytest.approx(depth, rel=0.1)
    # Where both contradict each other, no bump becomes a dent.
    assert relief.depth(1 - height, normal * 0.5 + 0.5, size) == 0
    assert relief.depth(0 * height, normal * 0.5 + 0.5, size) == 0


@pytest.fixture(scope="module")
def finished(tmp_path_factory):
    """A material with a large enough picture to measure its depth."""
    folder = tmp_path_factory.mktemp("finished")
    height, normal = surface(128)
    grey = np.full((128, 128), 128, np.uint8)
    maps = {
        "base_color": png(folder / "c.png", np.dstack([grey, grey // 2, grey // 4]), SECRET),
        "normal": png(folder / "n.png", bytes_of(normal * 0.5 + 0.5)),
        "height": png(folder / "h.png", np.round(height * 65535).astype(np.uint16)),
        "roughness": png(folder / "r.png", grey + 40),
        "occlusion": png(folder / "o.png", grey + 80),
    }
    _, _, output = finish(folder, maps, metal="all")
    return output


def export(folder, material, profile, size=SIZE):
    files = {name[:-4]: str(material / name) for name in OUTPUTS}
    code, messages, output = run_tool("export_material", folder, **files, size=size, name="old_wall", profile=profile)
    if code == 0:
        for path in output.iterdir():
            content = path.read_bytes()
            assert SECRET.encode() not in content and str(material).encode() not in content, path.name
            assert str(folder).encode() not in content, path.name
        assert 3 <= len((output / "README.txt").read_text().splitlines()) <= 7
    return code, messages, output


def same(first, second):
    return np.array_equal(read_picture(first), read_picture(second))


def test_godot_files(finished, tmp_path):
    _, _, output = export(tmp_path, finished, "godot")
    for name in OUTPUTS:
        assert same(output / f"old_wall_{name}", finished / name)
    assert {path.name for path in output.glob("*.tres")} == {"old_wall.tres", "old_wall_world.tres"}


@needs_godot
def test_godot_loads_the_materials(finished, tmp_path):
    _, _, output = export(tmp_path / "export", finished, "godot")
    paths = ["res://old_wall.tres", "res://old_wall_world.tres"]
    plain, world = run_godot(tmp_path, output.iterdir(), "inspect_material.gd", *paths)
    for material in (plain, world):
        textures = material["textures"]
        assert (textures["albedo"], textures["orm"]) == ("old_wall_base_color.png", "old_wall_orm.png")
        assert textures["normal"] == "old_wall_normal.png" and material["normal"] and material["occlusion"]
        assert not material["parallax"]
    assert not plain["world"] and plain["scale"] == [1, 1, 1]
    assert plain["textures"]["heightmap"] == "old_wall_height.png"
    # Its shader moves the texture by a hundredth of this, as a share of one repeat.
    assert plain["depth"] / 100 * SIZE == pytest.approx(DEPTH, rel=0.03)
    assert world["world"] and world["scale"] == pytest.approx([1 / SIZE] * 3)


def test_unity_files(finished, tmp_path):
    _, _, output = export(tmp_path, finished, "unity")
    assert same(output / "old_wall_BaseMap.png", finished / "base_color.png")
    assert same(output / "old_wall_Normal.png", finished / "normal.png")
    assert same(output / "old_wall_Height.png", finished / "height.png")
    orm, mask = read_picture(finished / "orm.png"), read_picture(output / "old_wall_MaskMap.png")
    assert np.allclose(mask, np.stack([orm[..., 2], orm[..., 0], 0 * orm[..., 0], 1 - orm[..., 1]], -1), atol=1e-6)
    readme = (output / "README.txt").read_text()
    assert float(re.search(r"Height: ([\d.]+)", readme)[1]) * SIZE == pytest.approx(DEPTH, rel=0.05)
    assert float(re.search(r"([\d.]+) cm", readme)[1]) / 100 == pytest.approx(DEPTH, rel=0.05)


def test_unreal_files(finished, tmp_path):
    _, _, output = export(tmp_path, finished, "unreal")
    assert same(output / "T_old_wall_BC.png", finished / "base_color.png")
    assert same(output / "T_old_wall_ORM.png", finished / "orm.png")
    assert same(output / "T_old_wall_H.png", finished / "height.png")
    ours, theirs = read_picture(finished / "normal.png"), read_picture(output / "T_old_wall_N.png")
    assert np.allclose(theirs[..., 1], 1 - ours[..., 1], atol=1e-6) and np.ptp(ours[..., 1]) > 0.1
    assert np.array_equal(theirs[..., [0, 2]], ours[..., [0, 2]])


def test_blender_file(finished, tmp_path):
    _, _, output = export(tmp_path, finished, "blender")
    bpy.ops.wm.open_mainfile(filepath=str(output / "old_wall.blend"))
    material = bpy.data.materials["old_wall"]
    assert material.asset_data
    preview = np.array(material.preview.image_pixels_float).reshape(*material.preview.image_size, 4)
    assert preview.shape[0] >= 128 and 0.5 < (preview[..., 3] > 0.5).mean() < 0.95  # a ball

    nodes = {node.type: node for node in material.node_tree.nodes}
    assert nodes["DISPLACEMENT"].inputs["Scale"].default_value == pytest.approx(DEPTH, rel=0.03)
    assert nodes["DISPLACEMENT"].inputs["Height"].links[0].from_node.image.name == "old_wall_height"
    assert nodes["OUTPUT_MATERIAL"].inputs["Displacement"].links
    pictures = {"color": "base_color", "normal": "normal", "orm": "orm", "height": "height"}
    for name, file in pictures.items():
        image = bpy.data.images[f"old_wall_{name}"]
        assert image.packed_file.data == (finished / f"{file}.png").read_bytes()
        assert image.colorspace_settings.name == ("sRGB" if name == "color" else "Non-Color")


@pytest.mark.parametrize("size", [0, -1, float("nan")])
def test_impossible_size_is_explained(finished, tmp_path, size):
    code, messages, _ = export(tmp_path, finished, "godot", size)
    assert code == 1 and "metres" in messages[-1]["error"]
