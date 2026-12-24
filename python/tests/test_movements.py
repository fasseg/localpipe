"""The movements in `movements/`: that the list and the file belong together, and that a body that
follows them moves like a person. The space is that of a character: Y up, the front towards +Z, its
left side at +X, and the hips are 1 above the ground."""
import json
import re
import struct
import tomllib
from itertools import groupby

import numpy as np
import pytest
from conftest import ROOT, _turn

from skeleton import NAMES, PARENTS

FOLDER = ROOT / "movements"
LISTED = tomllib.loads((FOLDER / "movements.toml").read_text(encoding="utf-8"))["movement"]
IDS = [movement["id"] for movement in LISTED]
IN_GROUP = {movement["id"]: movement["group"] for movement in LISTED}
ON_THE_GROUND = [name for name in IDS if IN_GROUP[name] in ("Standing", "Working")] + [
    "walk", "run", "sprint", "walk_formal", "crouch_walk", "zombie_walk",
]
WALKING = ["walk", "run", "sprint", "walk_formal"]
KINDS = {5126: "<f4", 5122: "<i2"}
WIDTHS = {"SCALAR": 1, "VEC3": 3, "VEC4": 4, "MAT4": 16}


class Movements:
    """The file as numpy arrays. `channels` maps the ids to dictionaries from (bone, "rotation" or
    "translation") to times and values."""

    def __init__(self, path):
        content = path.read_bytes()
        length = struct.unpack_from("<I", content, 12)[0]
        self.document = json.loads(content[20 : 20 + length])
        self._data = content[28 + length :]
        self.nodes = self.document["nodes"]
        self.offsets = np.array([node["translation"] for node in self.nodes])
        self.channels = {}
        for animation in self.document["animations"]:
            channels = self.channels[animation["name"]] = {}
            for channel in animation["channels"]:
                sampler = animation["samplers"][channel["sampler"]]
                key = self.nodes[channel["target"]["node"]]["name"], channel["target"]["path"]
                assert key not in channels
                channels[key] = self.accessor(sampler["input"])[:, 0], self.accessor(sampler["output"])

    def accessor(self, index):
        accessor = self.document["accessors"][index]
        view = self.document["bufferViews"][accessor["bufferView"]]
        kind, width = KINDS[accessor["componentType"]], WIDTHS[accessor["type"]]
        start = view["byteOffset"] + accessor["byteOffset"]
        values = np.frombuffer(self._data, kind, accessor["count"] * width, start).reshape(-1, width)
        assert accessor.get("normalized", False) == (kind == "<i2")
        return values.astype(float) / 32767 if kind == "<i2" else values.astype(float)

    def body(self, name):
        """What a body does that follows a movement: the turn (frames x 23 x 3 x 3) and the start
        (frames x 23 x 3) of every bone, both in the space of the character."""
        channels = self.channels[name]
        frames = len(channels["Hips", "translation"][0])
        turns = np.tile(np.eye(3), (frames, len(NAMES), 1, 1))
        places = np.zeros((frames, len(NAMES), 3))
        for bone, parent in enumerate(PARENTS):
            if (NAMES[bone], "rotation") in channels:
                turns[:, bone] = [_turn(*value) for value in channels[NAMES[bone], "rotation"][1]]
            offset = np.tile(self.offsets[bone], (frames, 1))
            if NAMES[bone] == "Hips":
                offset = channels["Hips", "translation"][1]
            if parent >= 0:
                places[:, bone] = places[:, parent] + np.einsum("fij,fj->fi", turns[:, parent], offset)
                turns[:, bone] = turns[:, parent] @ turns[:, bone]
        return turns, places


@pytest.fixture(scope="module")
def movements():
    return Movements(FOLDER / "movements.glb")


def bone(values, name):
    return values[:, NAMES.index(name)]


def bends(turns, upper, lower, along):
    """Where the lower part of a limb points as seen from the upper one, which itself points `along`
    in the T-pose. Only the frames in which the joint is clearly bent."""
    seen = bone(turns, upper).swapaxes(-1, -2) @ bone(turns, lower) @ np.array(along, float)
    return seen[seen @ along < np.cos(np.radians(25))]


def test_list_and_file_belong_together(movements):
    assert list(movements.channels) == IDS and len(set(IDS)) == len(IDS)
    for movement in LISTED:
        assert set(movement) == {"id", "name", "group", "loops", "seconds", "source"}
        assert re.fullmatch("[a-z]+(_[a-z]+)*", movement["id"]) and movement["name"][0].isupper()
    for key in ("name", "source"):
        assert len({movement[key] for movement in LISTED}) == len(IDS), f"the same {key} twice"
    groups = [group for group, _ in groupby(IN_GROUP.values())]
    assert len(groups) == len(set(groups)), "a group is torn apart"


def test_skeleton_is_ours_in_the_t_pose(movements):
    assert not {"meshes", "materials", "images"} & movements.document.keys()
    assert [node["name"] for node in movements.nodes] == NAMES
    for index, node in enumerate(movements.nodes):
        assert node.keys() <= {"name", "translation", "children"}, "a bone is turned in the T-pose"
        assert all(PARENTS[child] == index for child in node.get("children", []))
    places = movements.offsets.copy()
    for index, parent in enumerate(PARENTS[1:], 1):
        places[index] += places[parent]
    assert places[NAMES.index("Root")] == pytest.approx([0, 0, 0])
    assert places[NAMES.index("Hips")] == pytest.approx([0, 1, 0])
    arm = places[[NAMES.index(f"Left{part}") for part in ("UpperArm", "LowerArm", "Hand")]]
    assert np.ptp(arm[:, 1:], axis=0) == pytest.approx([0, 0], abs=1e-6) and (np.diff(arm[:, 0]) > 0.2).all()
    for index, name in enumerate(NAMES):
        if name.startswith("Left"):
            mirrored = places[NAMES.index(name.replace("Left", "Right"))] * [-1, 1, 1]
            assert places[index] == pytest.approx(mirrored, abs=1e-5) and places[index][0] > 0.01
    skin = movements.document["skins"][0]
    assert skin["joints"] == list(range(len(NAMES)))
    back = movements.accessor(skin["inverseBindMatrices"]).reshape(-1, 4, 4)
    assert back[:, 3, :3] == pytest.approx(-places, abs=1e-6)


@pytest.mark.parametrize("name", IDS)
def test_numbers_are_sound(movements, name):
    movement = LISTED[IDS.index(name)]
    channels = movements.channels[name]
    assert ("Root", "rotation") not in channels
    assert [key for key in channels if key[1] == "translation"] == [("Hips", "translation")]
    frames = round(movement["seconds"] * 30) + 1
    for (_, path), (times, values) in channels.items():
        assert times == pytest.approx(np.arange(frames) / 30, abs=1e-5)
        assert times[-1] == pytest.approx(movement["seconds"], abs=1e-3)
        assert len(values) == frames and np.isfinite(values).all()
        if path == "rotation":
            assert np.linalg.norm(values, axis=1) == pytest.approx(np.ones(frames), abs=1e-4)
            assert ((values[1:] * values[:-1]).sum(axis=1) > 0).all(), "takes the long way round"


@pytest.mark.parametrize("name", [movement["id"] for movement in LISTED if movement["loops"]])
def test_loops_end_where_they_begin(movements, name):
    """Others may do so, too: a punch ends where it began, but happens once."""
    turns, places = movements.body(name)
    away = np.linalg.norm(turns[-1] - turns[0], axis=(-2, -1)).max() / np.sqrt(8)
    assert np.degrees(2 * np.arcsin(min(away, 1))) < 2
    assert np.linalg.norm(places[-1] - places[0], axis=1).max() < 0.02


@pytest.mark.parametrize("name", ON_THE_GROUND)
def test_feet_are_on_the_ground(movements, name):
    _, places = movements.body(name)
    feet = np.stack([bone(places, f"{side}{part}")[:, 1] for side in ("Left", "Right") for part in ("Foot", "Toes")])
    lowest = feet.min(axis=0)
    assert lowest.min() > -0.03
    # In a run, both feet are in the air for a while.
    assert (lowest.min() if name in ("run", "sprint") else lowest.max()) < 0.05, "hovers"


@pytest.mark.parametrize("name", IDS)
def test_stays_in_place(movements, name):
    hips = movements.channels[name]["Hips", "translation"][1]
    assert np.abs(hips[:, [0, 2]]).max() < 0.75
    if name in WALKING:
        assert np.ptp(hips[:, [0, 2]], axis=0).max() < 0.1


@pytest.mark.parametrize("name", [*WALKING, "idle", "crouch_walk", "zombie_walk", "sit", "talk"])
def test_sides_and_front(movements, name):
    turns, places = movements.body(name)
    for part in ("UpperLeg", "LowerLeg", "Foot", "UpperArm", "LowerArm"):
        assert (bone(places, f"Left{part}")[:, 0] > bone(places, f"Right{part}")[:, 0]).all(), part
    for side in ("Left", "Right"):
        foot = bone(places, f"{side}Toes") - bone(places, f"{side}Foot")
        standing = bone(places, f"{side}Toes")[:, 1] < 0.03  # one in the air may point anywhere
        assert standing.any() and (foot[standing, 2] > 0).all(), "the toes point backwards"
    assert (bone(places, "Head")[:, 1] > bone(places, "Hips")[:, 1] + 0.3).all()


@pytest.mark.parametrize("name", IDS)
def test_knees_bend_backwards(movements, name):
    turns, _ = movements.body(name)
    for side in ("Left", "Right"):
        assert (bends(turns, f"{side}UpperLeg", f"{side}LowerLeg", (0, -1, 0))[:, 2] < 0).all()


@pytest.mark.parametrize("name", ON_THE_GROUND)
def test_elbows_bend_forwards(movements, name):
    """Only where the arms do nothing wild: in the packs, some upper arms are twisted in throws and falls."""
    turns, _ = movements.body(name)
    for side, outwards in (("Left", 1), ("Right", -1)):
        assert (bends(turns, f"{side}UpperArm", f"{side}LowerArm", (outwards, 0, 0))[:, 2] > 0).all()


@pytest.mark.parametrize("name", WALKING)
def test_arms_swing_against_the_legs(movements, name):
    _, places = movements.body(name)
    arms, legs = (
        bone(places, f"Left{part}")[:, 2] - bone(places, f"Right{part}")[:, 2] for part in ("Hand", "Foot")
    )
    assert np.corrcoef(arms, legs)[0, 1] < -0.7
    assert np.ptp(legs) > 0.5, "no steps"
