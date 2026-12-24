"""Builds movements/movements.glb, the movements of all characters, from Quaternius' animation packs.

Usage: runtime/venv-tools/bin/python -I scripts/make_movements.py UAL1_Standard.fbx UAL2_Standard.fbx
(movements/README.md says where to get them). Which movements end up in the file, and under which
name, is up to movements/movements.toml. Fails if `loops` or `seconds` there are wrong.

The file holds how far every bone is turned away from the T-pose, in the space of a character: Y up,
the front towards +Z, its left side at +X. It holds nothing about the axes of the bones themselves,
so a movement fits every skeleton with the same 23 bones.
"""
import json
import struct
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# At the end, so that no file there can hide another module.
sys.path.append(str(ROOT / "python/tools"))

import bpy
import numpy as np
from mathutils import Matrix, Vector

from skeleton import NAMES, PARENTS

MOVEMENTS = ROOT / "movements"
PACKS = {"UAL1_Standard": "Universal Animation Library", "UAL2_Standard": "Universal Animation Library 2"}
FRAMES_PER_SECOND = 30

_LIMBS = {
    "Shoulder": "clavicle", "UpperArm": "upperarm", "LowerArm": "lowerarm", "Hand": "hand",
    "UpperLeg": "thigh", "LowerLeg": "calf", "Foot": "foot", "Toes": "ball",
}
# What our bones are called in the packs. Their fingers have no counterpart.
SOURCE_BONES = {
    "Root": "root", "Hips": "pelvis", "Spine": "spine_01", "Chest": "spine_02", "UpperChest": "spine_03",
    "Neck": "neck_01", "Head": "Head",
    **{f"{side}{ours}": f"{theirs}_{side[0].lower()}" for side in ("Left", "Right") for ours, theirs in _LIMBS.items()},
}
HIPS = NAMES.index("Hips")

# In Blender the packs have Z up and look towards +Y, with their left side at -X.
TO_OURS = np.array([[-1, 0, 0], [0, 0, 1], [0, 1, 0]], float)

# A pose is the same as another one up to this many degrees in every bone, and this share of the
# height of the hips. Real loops are off by up to 1.3 degrees, all others by more than 20.
SAME_TURN, SAME_PLACE = 2.0, 0.01
# Bones that are never turned further than this (in degrees) do not move.
STILL = 0.01


def main(paths):
    listed = tomllib.loads((MOVEMENTS / "movements.toml").read_text(encoding="utf-8"))["movement"]
    clips, body = {}, None
    for path in paths:
        if path.stem not in PACKS:
            sys.exit(f"{path.name} is none of the packs: {', '.join(PACKS)}")
        body, found = read_pack(path)
        clips.update({f"{PACKS[path.stem]}: {clip}": poses for clip, poses in found.items()})
    if missing := [movement["source"] for movement in listed if movement["source"] not in clips]:
        sys.exit(f"Not in the given files: {', '.join(missing)}")
    movements = {movement["id"]: clips[movement["source"]] for movement in listed}
    if wrong := [line for movement in listed for line in differences(movement, *movements[movement["id"]])]:
        sys.exit("movements.toml does not fit:\n" + "\n".join(wrong))
    content = glb(body, movements)
    (MOVEMENTS / "movements.glb").write_bytes(content)
    print(f"{len(movements)} movements, {len(content) / 1e6:.2f} MB")


def differences(movement, turns, hips):
    """What movements.toml says about a movement and is not so."""
    seconds = round((len(turns) - 1) / FRAMES_PER_SECOND, 3)
    if movement["seconds"] != seconds:
        yield f"{movement['id']}: seconds = {seconds}"
    apart = degrees(turns[-1] @ turns[0].swapaxes(-1, -2)).max()
    loops = bool(apart < SAME_TURN and np.linalg.norm(hips[-1] - hips[0]) < SAME_PLACE)
    if movement["loops"] and not loops:
        yield f"{movement['id']}: loops = false, the ends are {apart:.1f} degrees apart"


def read_pack(path):
    """Where every bone starts, seen from its parent in the T-pose, and all clips: the turns of the
    bones away from the T-pose (frames x 23 x 3 x 3) and the places of the hips (frames x 3). The
    hips of the T-pose are at (0, 1, 0)."""
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.wm.fbx_import(filepath=str(path))
    rig = next(thing for thing in bpy.data.objects if thing.type == "ARMATURE")
    for mesh in [thing for thing in bpy.data.objects if thing.type == "MESH"]:
        bpy.data.objects.remove(mesh)  # would be bent for every frame
    bones = [SOURCE_BONES[name] for name in NAMES]
    rest_turns, rest_places = _split([rig.matrix_world @ rig.data.bones[bone].matrix_local for bone in bones])
    straight = _straight_arms(rest_places)
    t_pose = straight @ rest_turns
    height = rest_places[HIPS, 1]
    middle = rest_places[HIPS] * [1, 0, 1]

    offsets = np.zeros((len(NAMES), 3))
    for bone, parent in enumerate(PARENTS[1:], 1):
        offsets[bone] = straight[parent] @ (rest_places[bone] - rest_places[parent]) / height
    offsets[HIPS] = 0, 1, 0

    clips = {}
    for action in bpy.data.actions:
        turns, places = _split(_frames(rig, action, bones))
        if np.abs(places[:, 0]).max() > 1e-4:
            sys.exit(f"{action.name} moves away. Use the version that stays in place.")
        hips = (places[:, HIPS] - middle) / height
        if hips[0, 1] < 0:
            # Swimming: the packs have the surface of the water at the height 0, and the body below.
            hips[:, 1] += 1 - hips[0, 1]
        clips[action.name.split("|")[-1]] = turns @ t_pose.swapaxes(-1, -2), hips
    return offsets, clips


def _frames(rig, action, bones):
    """The matrices of the bones in every frame. The packs have a key in each, at our frame rate."""
    for bone in rig.pose.bones:
        bone.matrix_basis = Matrix()  # what the clip before has left
    rig.animation_data.action = action
    rig.animation_data.action_slot = action.slots[0]
    first, last = (round(frame) for frame in action.frame_range)
    matrices = []
    for frame in range(first, last + 1):
        bpy.context.scene.frame_set(frame)
        matrices.append([rig.matrix_world @ rig.pose.bones[bone].matrix for bone in bones])
    return matrices


def _split(matrices):
    """Turns and places in our space."""
    matrices = np.array(matrices, float)
    turns = matrices[..., :3, :3] / np.linalg.norm(matrices[..., :3, :3], axis=-2, keepdims=True)
    return TO_OURS @ turns @ TO_OURS.T, matrices[..., :3, 3] @ TO_OURS.T


def _straight_arms(places):
    """What turns the arms of the packs into those of the T-pose. Their elbows are bent by two
    degrees. The other bones stay as they are, because their directions are the shape of the body."""
    straight = np.tile(np.eye(3), (len(NAMES), 1, 1))
    for side, outwards in (("Left", (1, 0, 0)), ("Right", (-1, 0, 0))):
        upper, lower, hand = (NAMES.index(f"{side}{bone}") for bone in ("UpperArm", "LowerArm", "Hand"))
        straight[upper] = _shortest_turn(places[lower] - places[upper], outwards)
        straight[lower] = straight[hand] = _shortest_turn(places[hand] - places[lower], outwards)
    return straight


def _shortest_turn(start, end):
    return np.array(Vector(start).rotation_difference(Vector(end)).to_matrix())


def degrees(turns):
    """The angles of rotation matrices. Exact for small ones, unlike the arc cosine of the trace."""
    apart = np.linalg.norm(turns - np.eye(3), axis=(-2, -1)) / np.sqrt(8)
    return np.degrees(2 * np.arcsin(np.clip(apart, 0, 1)))


def glb(offsets, movements):
    """The file: 23 nodes, a skin that marks them as bones, and an animation for every movement."""
    parts = {"times": bytearray(), "numbers": bytearray(), "turns": bytearray()}
    accessors = []

    def accessor(part, values, kind, **described):
        view = list(parts).index(part)
        accessors.append({"bufferView": view, "byteOffset": len(parts[part]), "count": len(values), **described})
        parts[part] += values.astype(kind).tobytes()
        return len(accessors) - 1

    animations = []
    times = {}  # movements of the same length share them
    for name, (turns, hips) in movements.items():
        count = len(turns)
        if count not in times:
            seconds = (np.arange(count) / FRAMES_PER_SECOND).astype("<f4")
            limits = {"min": [0.0], "max": [float(seconds[-1])]}
            times[count] = accessor("times", seconds, "<f4", componentType=5126, type="SCALAR", **limits)
        samplers, channels = [], []

        def channel(bone, path, output):
            channels.append({"sampler": len(samplers), "target": {"node": bone, "path": path}})
            samplers.append({"input": times[count], "output": output})

        channel(HIPS, "translation", accessor("numbers", hips, "<f4", componentType=5126, type="VEC3"))
        for bone, parent in enumerate(PARENTS):
            local = turns[:, bone] if parent < 0 else turns[:, parent].swapaxes(-1, -2) @ turns[:, bone]
            if degrees(local).max() > STILL:
                values = np.round(_quaternions(local) * 32767)
                channel(bone, "rotation", accessor(
                    "turns", values, "<i2", componentType=5122, type="VEC4", normalized=True,
                ))
        animations.append({"name": name, "samplers": samplers, "channels": channels})

    matrices = np.tile(np.eye(4), (len(NAMES), 1, 1))
    matrices[:, 3, :3] = -_places(offsets)  # glTF writes column after column
    skin = {
        "joints": list(range(len(NAMES))),
        "skeleton": 0,
        "inverseBindMatrices": accessor("numbers", matrices.reshape(-1, 16), "<f4", componentType=5126, type="MAT4"),
    }
    views, start = [], 0
    for part in parts.values():
        views.append({"buffer": 0, "byteOffset": start, "byteLength": len(part)})
        start += len(part)
    document = {
        "asset": {"version": "2.0", "generator": "localpipe", "copyright": "CC0 1.0, animations by Quaternius"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": _nodes(offsets),
        "skins": [skin],
        "animations": animations,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": start}],
    }
    text = json.dumps(document, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 4)
    return (
        struct.pack("<4sII", b"glTF", 2, 28 + len(text) + start)
        + struct.pack("<I4s", len(text), b"JSON") + text
        + struct.pack("<I4s", start, b"BIN\0") + b"".join(parts.values())
    )


def _nodes(offsets):
    nodes = [{"name": name, "translation": offset.astype("<f4").tolist()} for name, offset in zip(NAMES, offsets)]
    for bone, parent in enumerate(PARENTS[1:], 1):
        nodes[parent].setdefault("children", []).append(bone)
    return nodes


def _places(offsets):
    """Where the bones start in the T-pose. Parents come before their children."""
    places = offsets.copy()
    for bone, parent in enumerate(PARENTS[1:], 1):
        places[bone] += places[parent]
    return places


def _quaternions(turns):
    """As x, y, z, w. Each is on the same side as the one before, so that values between two frames
    take the short way."""
    values = np.array([Matrix(turn).to_quaternion() for turn in turns], float)[:, [1, 2, 3, 0]]
    if values[0, 3] < 0:
        values[0] *= -1
    for before, value in zip(values, values[1:]):
        if before @ value < 0:
            value *= -1
    return values / np.linalg.norm(values, axis=1, keepdims=True)


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    main([Path(path) for path in sys.argv[1:]])
