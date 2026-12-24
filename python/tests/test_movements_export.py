"""The movements inside of exported characters. What a body has to do is worked out here a second time, bone
by bone and without the tools. Then every engine's file is played and compared with that."""
import json
import re

import bpy
import numpy as np
import pytest
from conftest import ROOT, fbx_settings, load_fbx, needs_godot, run_godot, run_tool
from test_character import (
    BLENDER, BONES, HEADS, LEVELS, NAME, NAMES, UNREAL, Character, _figure, _turned, _write_character, load_glb,
    parent, stretched,
)
from test_movements import Movements

import movements

FILE = ROOT / "movements/movements.glb"
CHOSEN = [("walk", "Walk", True), ("punch", "Punch", False), ("sit", "Sit", True)]
IDS = [name for name, _, _ in CHOSEN]
REQUEST = {"file": str(FILE), "list": [{"id": name, "name": label, "loops": loops} for name, label, loops in CHOSEN]}
UNREAL_FILES = {name: f"A_{NAME}_{name.capitalize()}.fbx" for name in IDS}
FEET = ["LeftFoot", "LeftToes", "RightFoot", "RightToes"]
HEAD_ARRAY = np.array([HEADS[bone] for bone in BONES], float)
# Godot leaves out some frames of animations. In the files for the other engines, it must not do so here.
EXACT = """[remap]

importer="scene"
importer_version=1

[params]

_subresources={"nodes": {"PATH:AnimationPlayer": {"optimizer/enabled": false}}}
gltf/texture_map_mode=1
fbx/importer=0
"""


@pytest.fixture(scope="module")
def source():
    return Movements(FILE)


@pytest.fixture(scope="module")
def expected(source):
    """The places of the bones of the test character: movement -> frames x 23 x 3."""
    return {name: places_of(source, name, HEAD_ARRAY) for name in IDS}


def places_of(source, name, heads):
    """Where the bones of a body begin that follows a movement, frame by frame."""
    turns, own = source.body(name)
    rest = np.zeros((len(BONES), 3))
    for index, bone in enumerate(BONES):
        rest[index] = source.offsets[index] + (rest[BONES.index(parent(bone))] if parent(bone) else 0)
    height = heads[1, 1] - heads[0, 1]
    feet = [BONES.index(foot) for foot in FEET]
    straight = {bone: np.eye(3) for bone in BONES}
    for side, x in (("Left", 1), ("Right", -1)):
        for bone, after in (("UpperArm", "LowerArm"), ("LowerArm", "Hand")):
            arm = heads[BONES.index(side + after)] - heads[BONES.index(side + bone)]
            axis = np.cross(arm, (x, 0, 0))
            angle = np.degrees(np.arccos(arm[0] * x / np.linalg.norm(arm)))
            straight[side + bone] = _turned(axis, angle) if angle > 0.01 else np.eye(3)
        straight[f"{side}Hand"] = straight[f"{side}LowerArm"]
    found = []
    for turn, there in zip(turns, own):
        places = [heads[0]]
        for index, bone in enumerate(BONES[1:], 1):
            above = BONES.index(parent(bone))
            if bone == "Hips":
                x, y, z = there[1] * height
                places.append(np.array([heads[1, 0] + x, heads[0, 1] + y, heads[1, 2] + z]))
            else:
                arm = heads[index] - heads[above]
                places.append(places[above] + turn[above] @ straight[BONES[above]] @ arm)
        places = np.array(places)
        rise = min(places[foot, 1] - heads[foot, 1] for foot in feet)
        places[1:, 1] += min(there[foot, 1] - rest[foot, 1] for foot in feet) * height - rise
        found.append(places)
    return np.array(found)


def read(*ids):
    return movements.read({"file": str(FILE), "list": [{"id": name} for name in ids]})


def body(legs=1.0, size=1.0):
    """The test character with other legs, and in another size."""
    heads = HEAD_ARRAY.copy()
    longer = heads[BONES.index("LeftUpperLeg"), 1] * (legs - 1)
    for index, bone in enumerate(BONES):
        if bone.endswith(("Leg", "Foot", "Toes")):
            heads[index, 1] *= legs
        elif bone != "Root":
            heads[index, 1] += longer
    return heads * size


def test_t_pose_only_stretches_the_arms():
    (movement,) = read("idle")
    still = movements.Movement("still", "Still", False, np.tile(np.eye(3), (2, 23, 1, 1)),
                               np.array([[0, 1.0, 0]] * 2), np.zeros(2))
    turns, places = movements.follow(still, HEAD_ARRAY)
    assert np.allclose(turns[0], turns[1]) and movement.turns.shape[1:] == turns.shape[1:]
    for index, bone in enumerate(BONES):
        if bone.endswith(("LowerArm", "Hand")):
            arm = places[0, index] - places[0, index - 1]
            length = np.linalg.norm(HEAD_ARRAY[index] - HEAD_ARRAY[index - 1])
            assert arm == pytest.approx([length if bone.startswith("Left") else -length, 0, 0], abs=1e-9), bone
        else:
            assert places[0, index] == pytest.approx(HEAD_ARRAY[index], abs=1e-9), bone


@pytest.mark.parametrize("heads", [body(), body(legs=0.6), body(legs=1.4), body(size=0.3)],
                         ids=["usual", "short legs", "long legs", "small"])
def test_formula(source, heads):
    height = heads[1, 1] - heads[0, 1]
    for movement in read("walk", "run", "sit", "climb_ledge", "die", "swim"):
        turns, places = movements.follow(movement, heads)
        assert places == pytest.approx(places_of(source, movement.id, heads), abs=1e-4 * height)
        assert np.allclose(turns @ turns.swapaxes(-1, -2), np.eye(3)) and np.allclose(places[:, 0], heads[0])


@pytest.mark.parametrize("legs", [0.6, 1.0, 1.4])
def test_feet_stay_on_the_ground(legs):
    heads = body(legs)
    feet = [BONES.index(foot) for foot in FEET]
    for movement in read("idle", "walk", "crouch", "sit", "dance"):
        _, places = movements.follow(movement, heads)
        assert np.abs((places[:, feet, 1] - heads[feet, 1]).min(axis=1)).max() < 0.02, movement.id


def test_pose_of_the_arms_makes_no_difference():
    """The same body once with one arm stretched out and once with both hanging down."""
    hanging = HEAD_ARRAY.copy()
    for side in ("Left", "Right"):
        for bone, after in (("UpperArm", "LowerArm"), ("LowerArm", "Hand")):
            start, end = BONES.index(side + bone), BONES.index(side + after)
            length = np.linalg.norm(HEAD_ARRAY[end] - HEAD_ARRAY[start])
            hanging[end] = hanging[start] + [0, -length, 0]
    for movement in read("run", "arms_folded"):
        assert movements.follow(movement, hanging)[1] == pytest.approx(movements.follow(movement, HEAD_ARRAY)[1])


def test_quaternions_take_the_short_way():
    around = np.array([_turned((1, 2, 3), angle) for angle in range(0, 1080, 10)])
    values = movements.quaternions(around)
    assert ((values[1:] * values[:-1]).sum(axis=1) > 0.99).all() and values[0, 3] > 0
    assert np.allclose(movements.glb.turns(values), around)


@pytest.fixture(scope="module")
def character(tmp_path_factory):
    """The one of `test_character`, with one hanging arm."""
    path = tmp_path_factory.mktemp("character") / "model.glb"
    _write_character(path, [_figure(columns, rings) for columns, rings in [(12, 6), (8, 4), (5, 2)]])
    return path


def export(folder, model, profile, **more):
    code, messages, output = run_tool("export_character", folder, model=str(model), name=NAME, profile=profile, **more)
    assert code == 0, messages[-1]
    return output


@pytest.fixture(scope="module")
def outputs(character, tmp_path_factory):
    folder = tmp_path_factory.mktemp("moving")
    return {profile: export(folder / profile, character, profile, movements=REQUEST) for profile in NAMES}


@pytest.fixture(scope="module")
def without(character, tmp_path_factory):
    folder = tmp_path_factory.mktemp("still")
    return {profile: export(folder / profile, character, profile) for profile in NAMES}


class Played(Character):
    """A GLB whose animations can be played, read without Blender."""

    def animations(self):
        """For every animation the times of its frames and the values of its channels."""
        nodes, found = self.document["nodes"], {}
        for animation in self.document["animations"]:
            channels, times = {}, None
            for channel in animation["channels"]:
                sampler = animation["samplers"][channel["sampler"]]
                times = self._numbers(sampler["input"])[:, 0]
                channels[nodes[channel["target"]["node"]]["name"], channel["target"]["path"]] = (
                    self._numbers(sampler["output"]))
            found[animation["name"]] = times, channels
        return found

    def places(self, channels, frame):
        """Where the bones begin in a frame, by name."""
        nodes = {node["name"]: node for node in self.document["nodes"]}
        worlds = {"": np.eye(4)}
        waiting = list(self.bones)
        while waiting:
            bone = waiting.pop(0)
            if self.parents[bone] not in worlds:
                waiting.append(bone)
                continue
            local = {path: channels[bone, path][frame] if (bone, path) in channels else nodes[bone].get(path, rest)
                     for path, rest in (("translation", (0, 0, 0)), ("rotation", (0, 0, 0, 1)))}
            matrix = np.eye(4)
            matrix[:3, :3] = movements.glb.turns(np.array([local["rotation"]], float))[0]
            matrix[:3, 3] = local["translation"]
            worlds[bone] = worlds[self.parents[bone]] @ matrix
        return {bone: worlds[bone][:3, 3] for bone in self.bones}

    def _numbers(self, index):
        accessor = self.document["accessors"][index]
        if accessor["componentType"] == 5122:
            assert accessor["normalized"]
        view = self.document["bufferViews"][accessor["bufferView"]]
        kind = {5126: "<f4", 5122: "<i2"}[accessor["componentType"]]
        width = {"SCALAR": 1, "VEC3": 3, "VEC4": 4}[accessor["type"]]
        start = view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
        assert start % 4 == 0
        values = np.frombuffer(self._data, kind, accessor["count"] * width, start).reshape(-1, width)
        return values / 32767 if kind == "<i2" else values


def some_frames(places):
    return sorted({0, len(places) // 3, len(places) * 2 // 3, len(places) - 1})


@pytest.mark.parametrize("profile", ["godot", "blender"])
def test_glb_holds_the_movements(outputs, expected, profile):
    names = dict(zip(NAMES[profile], BONES))
    glb = Played(outputs[profile] / f"{NAME}.glb")
    animations = glb.animations()
    assert list(animations) == IDS
    for name, (times, channels) in animations.items():
        assert times == pytest.approx(np.arange(len(expected[name])) / 30, abs=1e-5)
        # All bones, so that nothing is left over from the movement before.
        assert {names[bone] for bone, path in channels if path == "rotation"} == set(BONES) - {"Root"}
        assert [names[bone] for bone, path in channels if path == "translation"] == ["Hips"]
        for frame in some_frames(expected[name]):
            places = {names[bone]: place for bone, place in glb.places(channels, frame).items()}
            assert np.array([places[bone] for bone in BONES]) == pytest.approx(expected[name][frame], abs=2e-4)


def play_in_blender(names, expected, tolerance):
    """Compares the joints of the skeleton in the scene with the formula, one action after the other."""
    skeleton = next(thing for thing in bpy.data.objects if thing.type == "ARMATURE")
    for track in skeleton.animation_data.nla_tracks:
        assert track.mute
    scene, fps = bpy.context.scene, bpy.context.scene.render.fps
    for action in bpy.data.actions:
        name = action.name.split("|")[-1]
        places = expected[name]
        first, last = action.frame_range
        assert (last - first) / fps == pytest.approx((len(places) - 1) / 30, abs=1e-3)
        skeleton.animation_data.action = action
        skeleton.animation_data.action_slot = action.slots[0]
        for frame in some_frames(places):
            time = first + frame / 30 * fps + 1e-4
            scene.frame_set(int(time), subframe=time % 1)
            for bone, place in zip(names, places[frame]):
                # The root of an FBX is the skeleton itself or one of its bones, as the importer likes.
                pose = skeleton.pose.bones.get(bone)
                x, y, z = (skeleton.matrix_world @ pose.matrix if pose else skeleton.matrix_world).translation
                assert (x, z, -y) == pytest.approx(place, abs=tolerance), (name, frame, bone)


def test_blender_lists_the_movements(outputs, expected):
    load_glb(outputs["blender"] / f"{NAME}.glb")
    assert sorted(action.name for action in bpy.data.actions) == sorted(IDS)
    play_in_blender(BLENDER, expected, 1e-3)


def test_unity_has_one_take_per_movement(outputs, without, expected):
    path = outputs["unity"] / f"{NAME}.fbx"
    assert takes(path) == IDS
    assert_same_character(path, without["unity"] / f"{NAME}.fbx")
    load_fbx(path)
    assert len(bpy.data.actions) == len(IDS)
    play_in_blender(BONES, expected, 1e-3)


def test_unreal_has_one_file_per_movement(outputs, without, expected):
    output, character = outputs["unreal"], f"SK_{NAME}.fbx"
    before = [path.name for path in without["unreal"].iterdir()]
    assert sorted(path.name for path in output.iterdir()) == sorted([*before, *UNREAL_FILES.values()])
    assert not takes(output / character)
    assert_same_character(output / character, without["unreal"] / character)
    for name, file in UNREAL_FILES.items():
        assert takes(output / file) == [name]
        settings, models, geometry, attributes = fbx_settings(output / file)
        whole, bones, _, _ = fbx_settings(output / character)
        for key in ("UnitScaleFactor", "UpAxis", "UpAxisSign", "FrontAxis", "FrontAxisSign"):
            assert settings[key] == whole[key]
        assert not geometry and attributes == {bone: "LimbNode" for bone in UNREAL}
        assert models.keys() == set(UNREAL)
        for bone in UNREAL:
            assert_same_place(models[bone], bones[bone])
        load_fbx(output / file)
        assert len(bpy.data.actions) == 1
        play_in_blender(UNREAL, expected, 1e-3)


def takes(path):
    """The names of the animations in an FBX, in their order."""
    from io_scene_fbx import parse_fbx

    root, _ = parse_fbx.parse(str(path))
    objects = next(element for element in root.elems if element.id == b"Objects")
    return [element.props[1].split(b"\0")[0].decode() for element in objects.elems if element.id == b"AnimationStack"]


def assert_same_character(path, still):
    """The file shows the character at rest, whatever it can do."""
    (settings, models, geometry, attributes), others = fbx_settings(path), fbx_settings(still)
    assert settings["UnitScaleFactor"] == others[0]["UnitScaleFactor"] and attributes == others[3]
    assert list(models) == list(others[1])
    for name in models:
        assert_same_place(models[name], others[1][name])
    for name, points in others[2].items():
        assert np.array_equal(geometry[name], points)


def assert_same_place(transforms, others):
    transforms, others = dict(transforms), dict(others)
    for kind, usual in (("Lcl Translation", 0), ("Lcl Rotation", 0), ("Lcl Scaling", 1)):
        first, second = (values.get(kind, [usual] * 3) for values in (transforms, others))
        assert first == pytest.approx(second, abs=1e-3)


@pytest.fixture(scope="module")
def in_godot(outputs, expected, tmp_path_factory):
    """What Godot shows of the file for Godot, with and without its settings, and of the FBX files."""
    folder = tmp_path_factory.mktemp("godot")
    plain = folder / "plain.glb"
    plain.write_bytes((outputs["godot"] / f"{NAME}.glb").read_bytes())
    files = [path for profile in ("godot", "unity", "unreal") for path in outputs[profile].iterdir()
             if path.suffix in (".glb", ".import", ".fbx") and not path.name.startswith("SK_")]
    others = {"plain.glb": IDS, f"{NAME}.fbx": IDS} | {file: [name] for name, file in UNREAL_FILES.items()}
    for file in others:
        (folder / f"{file}.import").write_text(EXACT)
        files.append(folder / f"{file}.import")
    times = {name: [frame / 30 for frame in some_frames(expected[name])] for name in IDS}
    wanted = {file: {name: times[name] for name in names} for file, names in {f"{NAME}.glb": IDS, **others}.items()}
    return run_godot(folder, [*files, plain], "inspect_movements.gd", json.dumps(wanted))


@needs_godot
def test_godot_plays_the_movements(in_godot, expected):
    """The import straightens the hanging arm of the character. The movements must not notice."""
    found = in_godot[f"{NAME}.glb"]
    assert {name: movement["loops"] for name, movement in found["animations"].items()} == {
        name: loops for name, _, loops in CHOSEN}
    assert_plays(found, BONES, expected, IDS)


@needs_godot
def test_godot_repeats_the_loops_only(in_godot, expected):
    """A tenth of a second after the end, a loop is where it was a tenth of a second after its start."""
    for name, _, loops in CHOSEN:
        places = in_godot[f"{NAME}.glb"]["played_on"][name]
        frame = 3 if loops else -1
        assert np.array([places[bone] for bone in BONES]) == pytest.approx(expected[name][frame], abs=0.003), name


@needs_godot
def test_godot_still_makes_a_humanoid(character, in_godot):
    """The skeleton at rest is the same as without movements, so animations of others fit as before."""
    source = Character(character)
    worlds = source.turned(stretched(source))
    for bone in BONES:
        assert in_godot[f"{NAME}.glb"]["rest"][bone] == pytest.approx(worlds[bone][:3, 3], abs=1e-4), bone


@needs_godot
def test_godot_plays_the_other_files(in_godot, expected):
    """Read by code that has nothing to do with Blender."""
    assert_plays(in_godot["plain.glb"], BONES, expected, IDS)
    assert_plays(in_godot[f"{NAME}.fbx"], BONES, expected, IDS)
    for name, file in UNREAL_FILES.items():
        assert_plays(in_godot[file], UNREAL, expected, [name])


def assert_plays(found, names, expected, ids):
    assert sorted(found["animations"]) == sorted(ids)
    for name in ids:
        places = expected[name]
        assert found["animations"][name]["length"] == pytest.approx((len(places) - 1) / 30, abs=1e-3)
        for frame, pose in zip(some_frames(places), found["poses"][name]):
            # The end of a loop counts as its start, which looks almost the same.
            tolerance = 0.02 if frame == len(places) - 1 else 0.001
            assert np.array([pose[bone] for bone in names]) == pytest.approx(places[frame], abs=tolerance), (name, frame)


def test_readme_adds_the_movements(outputs, without):
    for profile, output in outputs.items():
        text = (output / "README.txt").read_text()
        old = (without[profile] / "README.txt").read_text().splitlines()
        assert [line for line in text.splitlines() if line in old] == old, "something was dropped"
        new = " ".join(line for line in text.splitlines() if line not in old)
        names = [name.capitalize() for name in IDS] if profile == "unreal" else IDS
        assert ", ".join(names) in new and f": {names[0]}, {names[2]}." in new, "which are there, which repeat"
        assert "stay in place" in new and max(map(len, text.splitlines())) < 120


@pytest.mark.parametrize("nothing", [None, {"file": str(FILE), "list": []}], ids=["null", "empty list"])
def test_nothing_changes_without_movements(character, without, tmp_path, nothing):
    """Compares the files of Godot, which are the same byte by byte every time."""
    output = export(tmp_path / "godot", character, "godot", movements=nothing)
    for path in without["godot"].iterdir():
        assert (output / path.name).read_bytes() == path.read_bytes()


def test_no_trace_of_movements_without_them(without):
    for profile, output in without.items():
        assert "ovements" not in (output / "README.txt").read_text()
        for path in output.glob("*.fbx"):
            assert not takes(path)
        for path in output.glob("*.glb"):
            assert "animations" not in Character(path).document
    assert "nimation" not in (without["godot"] / f"{NAME}.glb.import").read_text()


def test_unknown_movement_is_explained(character, tmp_path):
    request = {"file": str(FILE), "list": [*REQUEST["list"], {"id": "fly", "name": "Fly like a bird", "loops": True}]}
    code, messages, _ = run_tool(
        "export_character", tmp_path, model=str(character), name=NAME, profile="godot", movements=request)
    assert code == 1 and "'Fly like a bird' does not exist" in messages[-1]["error"]
    assert re.search(r"\bfly\b", messages[-1]["detail"])


@pytest.mark.parametrize("content", [None, b"", b"glTF" + b"\0" * 40], ids=["missing", "empty", "damaged"])
def test_broken_file_is_explained(tmp_path, content):
    file = tmp_path / "movements.glb"
    if content is not None:
        file.write_bytes(content)
    with pytest.raises(movements.ToolError, match="could not be opened"):
        movements.read({"file": str(file), "list": REQUEST["list"]})
