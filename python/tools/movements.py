"""What the bones of a character do while it follows a movement of `movements/`. The 3D view of the app
follows the same rules, so a character moves in every engine as it does there.

Space as in `skeleton`: metres, Y up, front +Z, the left side at +X. A movement says how far every bone
is turned away from the T-pose. That is all it takes, because it does not depend on the axes that the
bones have in a file.
"""
import struct
from dataclasses import dataclass
from pathlib import Path

import numpy as np

import glb
from protocol import ToolError
from skeleton import NAMES, PARENTS

FRAMES_PER_SECOND = 30
ROOT, HIPS = NAMES.index("Root"), NAMES.index("Hips")
_FEET = [NAMES.index(name) for name in ("LeftFoot", "LeftToes", "RightFoot", "RightToes")]

NO_MOVEMENTS = "The movements could not be opened. Install the app again, or export without movements."


@dataclass(frozen=True)
class Movement:
    id: str
    name: str  # as the user sees it
    loops: bool
    turns: np.ndarray  # frames x 23 x 3 x 3: away from the T-pose, in the space of the character
    hips: np.ndarray  # frames x 3: where they are, in heights of the hips, with (0, 1, 0) at rest
    rise: np.ndarray  # frames: how high the lowest foot is above its place at rest, in the same unit

    @property
    def times(self):
        """When every frame is shown, in seconds."""
        return np.arange(len(self.hips)) / FRAMES_PER_SECOND


def read(request):
    """The movements that an export asks for, in its order. Without any the list is empty."""
    if not request or not request["list"]:
        return []
    wanted = {movement["id"]: movement for movement in request["list"]}
    try:
        bones, animations = glb.read_animations(Path(request["file"]), wanted)
        heads = np.array([bones[name][0] for name in NAMES])
        found = {name: _turns_and_hips(channels) for name, channels in animations.items()}
    except (OSError, ValueError, KeyError, IndexError, TypeError, struct.error) as error:
        raise ToolError(NO_MOVEMENTS, repr(error)) from error
    if missing := [movement for name, movement in wanted.items() if name not in found]:
        raise ToolError(
            f"The movement '{missing[0].get('name') or missing[0]['id']}' does not exist. "
            "Choose other movements and export again.",
            f"not in {request['file']}: {', '.join(movement['id'] for movement in missing)}",
        )
    return [
        Movement(name, movement.get("name") or name, bool(movement.get("loops")), *found[name],
                 _rise(_places(*found[name], heads), heads))
        for name, movement in wanted.items()
    ]


def _turns_and_hips(channels):
    """The turns of all bones in the space of the character, and the places of the hips."""
    hips = channels["Hips", "translation"].astype(float)
    turns = np.tile(np.eye(3), (len(hips), len(NAMES), 1, 1))
    for bone, name in enumerate(NAMES):
        if (name, "rotation") in channels:  # the others stay as they are, seen from their parent
            turns[:, bone] = glb.turns(channels[name, "rotation"].astype(float))
        if PARENTS[bone] >= 0:
            turns[:, bone] = turns[:, PARENTS[bone]] @ turns[:, bone]
    return turns, hips


def follow(movement, heads):
    """What a character does, given where its bones begin at rest (23 x 3): the turns of the bones away
    from its own rest (frames x 23 x 3 x 3), and where they begin (frames x 23 x 3)."""
    turns = movement.turns @ _into_t_pose(heads)
    places = _places(turns, movement.hips, heads)
    # Other legs than those of the source would let the feet float or sink into the ground.
    lift = movement.rise * _hip_height(heads) - _rise(places, heads)
    places[:, HIPS:, 1] += lift[:, None]
    return turns, places


def _into_t_pose(heads):
    """The turns that stretch the arms out to the sides. The other bones stay as they are: a flat foot
    or a bent neck is the shape of this character, not a pose."""
    turns = np.tile(np.eye(3), (len(NAMES), 1, 1))
    for side, outwards in (("Left", (1.0, 0.0, 0.0)), ("Right", (-1.0, 0.0, 0.0))):
        upper, lower, hand = (NAMES.index(f"{side}{bone}") for bone in ("UpperArm", "LowerArm", "Hand"))
        turns[upper] = _shortest_turn(heads[lower] - heads[upper], np.array(outwards))
        turns[lower] = turns[hand] = _shortest_turn(heads[hand] - heads[lower], np.array(outwards))
    return turns


def _shortest_turn(start, end):
    """From one direction onto another one, which has the length 1."""
    start = start / max(np.linalg.norm(start), 1e-12)
    x, y, z = np.cross(start, end)
    cosine = float(start @ end)
    if cosine < -1 + 1e-9:
        return np.diag([-1.0, 1.0, -1.0])  # straight back along X: a half turn around Y, as good as any
    cross = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    return np.eye(3) + cross + cross @ cross / (1 + cosine)


def _places(turns, hips, heads):
    """Where the bones begin after these turns. The root stays in its place."""
    places = np.tile(heads, (len(turns), 1, 1))
    places[:, HIPS] += (hips - [0, 1, 0]) * _hip_height(heads)
    for bone, parent in enumerate(PARENTS):
        if parent > ROOT:
            places[:, bone] = places[:, parent] + turns[:, parent] @ (heads[bone] - heads[parent])
    return places


def _hip_height(heads):
    return heads[HIPS, 1] - heads[ROOT, 1]


def _rise(places, heads):
    """How high the lowest foot is above its own place at rest, in every frame."""
    return (places[:, _FEET, 1] - heads[_FEET, 1]).min(axis=1)


def seen_from_parent(turns, rests):
    """The turns of the bones as files want them: as seen from the parent, given how the bones are turned
    in the file at rest (23 x 3 x 3, in our space)."""
    whole = turns @ rests
    seen = whole.copy()
    for bone, parent in enumerate(PARENTS):
        if parent >= 0:
            seen[:, bone] = whole[:, parent].swapaxes(-1, -2) @ whole[:, bone]
    return seen


def add_to_glb(path, chosen, names):
    """Puts the movements as animations into the file of a character. `names` says what our bones are
    called there. Every bone gets a channel for its turn, even if it is still: otherwise it would keep
    the pose of the movement before."""
    bones = glb.read_bones(path)
    heads, rests = (np.array(values) for values in zip(*[bones[names[name]] for name in NAMES]))
    animations = []
    for movement in chosen:
        turns, places = follow(movement, heads)
        seen = seen_from_parent(turns, rests)
        hips = (places[:, HIPS] - heads[ROOT]) @ rests[ROOT]
        channels = [(names["Hips"], "translation", hips)]
        channels += [
            (names[name], "rotation", quaternions(seen[:, bone])) for bone, name in enumerate(NAMES) if bone != ROOT
        ]
        animations.append((movement.id, movement.times, channels))
    glb.add_animations(path, animations)


def quaternions(turns):
    """The turns of a bone in all frames as rows of x, y, z, w. Each is on the same side as the one
    before, so that values between two frames take the short way."""
    m = turns.transpose(1, 2, 0)
    xy, xz, yz = m[0, 1] + m[1, 0], m[0, 2] + m[2, 0], m[1, 2] + m[2, 1]
    xw, yw, zw = m[2, 1] - m[1, 2], m[0, 2] - m[2, 0], m[1, 0] - m[0, 1]
    # Every row is the quaternion times four times one of its values. The largest is the most exact.
    products = np.array([
        [1 + m[0, 0] - m[1, 1] - m[2, 2], xy, xz, xw],
        [xy, 1 - m[0, 0] + m[1, 1] - m[2, 2], yz, yw],
        [xz, yz, 1 - m[0, 0] - m[1, 1] + m[2, 2], zw],
        [xw, yw, zw, 1 + m[0, 0] + m[1, 1] + m[2, 2]],
    ])
    best = np.einsum("iif->if", products).argmax(axis=0)
    values = products[best, :, np.arange(len(turns))]
    values /= np.linalg.norm(values, axis=1, keepdims=True)
    same_side = np.where((values[1:] * values[:-1]).sum(axis=1) < 0, -1.0, 1.0)
    return values * np.cumprod([-1.0 if values[0, 3] < 0 else 1.0, *same_side])[:, None]
