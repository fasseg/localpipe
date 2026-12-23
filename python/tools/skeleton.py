"""The 23 bones of a character, made from the 18 joints that the user placed.

Space as in the finished file: metres, Y up, front +Z, the left side of the character at +X. Every
bone runs along its own +Y, like the bones that Blender writes. The other two axes are those of
Godot's SkeletonProfileHumanoid, turned the shortest way onto the bone. So a character that stands
like that profile has its rest pose, both sides mirror each other, and animations made for humanoid
skeletons in Godot, Unity and Unreal fit without twisted limbs.
"""
from dataclasses import dataclass

import numpy as np

import voxels
from protocol import ToolError

JOINTS = [
    "hips", "chest", "neck", "head",
    "left_shoulder", "left_elbow", "left_wrist", "left_hip", "left_knee", "left_ankle", "left_toes",
    "right_shoulder", "right_elbow", "right_wrist", "right_hip", "right_knee", "right_ankle", "right_toes",
]

_UP, _FRONT, _LEFT = (0, 1, 0), (0, 0, 1), (1, 0, 0)
_DOWN, _BACK, _RIGHT = (0, -1, 0), (0, 0, -1), (-1, 0, 0)
_UPRIGHT = (_LEFT, _UP)
_LIMB = [
    # name, parent, the X and Y axis in Godot's profile for the left side
    ("Shoulder", "UpperChest", (_FRONT, _LEFT)),
    ("UpperArm", "LeftShoulder", (_BACK, _LEFT)),
    ("LowerArm", "LeftUpperArm", (_DOWN, _LEFT)),
    ("Hand", "LeftLowerArm", (_BACK, _LEFT)),
    ("UpperLeg", "Hips", (_RIGHT, _DOWN)),
    ("LowerLeg", "LeftUpperLeg", (_LEFT, _DOWN)),
    ("Foot", "LeftLowerLeg", (_RIGHT, _FRONT)),
    ("Toes", "LeftFoot", (_LEFT, _FRONT)),
]
# The right side of the profile is the left one in a mirror, with X pointing the other way again.
_MIRROR = np.array([-1, 1, 1])
BONES = [
    ("Root", None, _UPRIGHT), ("Hips", "Root", _UPRIGHT), ("Spine", "Hips", _UPRIGHT),
    ("Chest", "Spine", _UPRIGHT), ("UpperChest", "Chest", _UPRIGHT), ("Neck", "UpperChest", _UPRIGHT),
    ("Head", "Neck", _UPRIGHT),
    *[(f"Left{name}", parent, axes) for name, parent, axes in _LIMB],
    *[
        (f"Right{name}", parent.replace("Left", "Right"), (-(_MIRROR * x), _MIRROR * y))
        for name, parent, (x, y) in _LIMB
    ],
]
NAMES = [name for name, _, _ in BONES]
PARENTS = [NAMES.index(parent) if parent else -1 for _, parent, _ in BONES]

# The joints at which the bones of `_LIMB` after the collar bone start.
_LIMB_JOINTS = ("shoulder", "elbow", "wrist", "hip", "knee", "ankle", "toes")
# Where a collar bone starts: this share of the way from the neck to the shoulder, and this share
# of the way down from the neck to the chest.
COLLAR_OUT, COLLAR_DOWN = 0.2, 0.15
# Joints that are closer than this share of the model's height are on top of each other.
MIN_DISTANCE = 0.004
# No joint may be further outside the model than this share of its height.
MAX_OUTSIDE = 0.1


@dataclass(frozen=True)
class Skeleton:
    """Where every bone starts and ends, and its axes as the columns of a matrix. The ends of the
    bones without a child (head, hands, toes) come from `with_ends`."""

    heads: np.ndarray  # 23 x 3
    tails: np.ndarray  # 23 x 3
    axes: np.ndarray  # 23 x 3 x 3

    def head(self, name):
        return self.heads[NAMES.index(name)]

    def tail(self, name):
        return self.tails[NAMES.index(name)]

    def length(self, name):
        return float(np.linalg.norm(self.tail(name) - self.head(name)))

    def direction(self, name):
        return _unit(self.tail(name) - self.head(name))

    def with_ends(self, ends):
        """The same skeleton with other ends for some bones, given by name."""
        tails = self.tails.copy()
        for name, end in ends.items():
            tails[NAMES.index(name)] = end
        return _skeleton(self.heads, tails)


def outside_message(joint):
    return f"The joint '{_spoken(joint)}' is far outside the model. Drag it into the body and try again."


def read_joints(given, low, high):
    """The joints of a request as an array in the order of `JOINTS`, checked against the corners of
    the model."""
    try:
        joints = np.array([given[name] for name in JOINTS], float)
    except (KeyError, TypeError, ValueError) as error:
        raise ToolError("Some joints are missing. Place all 18 joints and try again.", repr(error)) from error
    if joints.shape != (len(JOINTS), 3) or not np.isfinite(joints).all():
        raise ToolError("Some joints are missing. Place all 18 joints and try again.", f"joints: {given}")
    height = float(high[1] - low[1])
    outside = np.maximum(low - joints, joints - high).max(axis=1)
    if outside.max() > MAX_OUTSIDE * height:
        raise ToolError(outside_message(JOINTS[outside.argmax()]))
    apart = np.linalg.norm(joints[:, None] - joints[None], axis=2) + np.eye(len(JOINTS))
    if apart.min() < MIN_DISTANCE * height:
        first, second = np.unravel_index(apart.argmin(), apart.shape)
        raise ToolError(
            f"The joints '{_spoken(JOINTS[first])}' and '{_spoken(JOINTS[second])}' are at the same place. "
            "Drag them apart and try again."
        )
    return joints


def _spoken(joint):
    return joint.replace("_", " ")


def from_joints(joints, ground):
    """The bones for joints in the order of `JOINTS`. `ground` is the height of the lowest point of
    the model. Head, hands and toes point straight on until `with_ends` knows better."""
    place = dict(zip(JOINTS, joints))
    hips, chest, neck = place["hips"], place["chest"], place["neck"]
    heads = {
        "Root": np.array([hips[0], ground, hips[2]]),
        "Hips": hips,
        "Spine": hips + (chest - hips) / 3,
        "Chest": hips + (chest - hips) * 2 / 3,
        "UpperChest": chest,
        "Neck": neck,
        "Head": place["head"],
    }
    for side in ("Left", "Right"):
        limbs = [place[f"{side.lower()}_{name}"] for name in _LIMB_JOINTS]
        collar = neck + (limbs[0] - neck) * COLLAR_OUT
        collar[1] = neck[1] - (neck[1] - chest[1]) * COLLAR_DOWN
        heads.update({f"{side}{name}": head for (name, _, _), head in zip(_LIMB, [collar, *limbs])})
    heads = np.array([heads[name] for name in NAMES])
    return _skeleton(heads, _first_ends(heads))


def _first_ends(heads):
    """Every bone ends where its first child starts. Those without a child go straight on."""
    tails = np.zeros_like(heads)
    for bone, name in enumerate(NAMES):
        children = [child for child, parent in enumerate(PARENTS) if parent == bone]
        if children:
            tails[bone] = heads[children[0]]
        elif name == "Head":
            tails[bone] = heads[bone] + [0, np.linalg.norm(heads[bone] - heads[PARENTS[bone]]) * 2, 0]
        else:
            tails[bone] = heads[bone] + (heads[bone] - heads[PARENTS[bone]]) * 0.5
    return tails


def _skeleton(heads, tails):
    axes = np.array([
        _turned_onto(np.array(x, float), np.array(y, float), _unit(tail - head)) if name != "Root" else np.eye(3)
        for (name, _, (x, y)), head, tail in zip(BONES, heads, tails)
    ])
    return Skeleton(heads, tails, axes)


def _turned_onto(x, y, direction):
    """The axes X, Y and Z after the shortest turn that brings Y onto the direction."""
    axes = np.column_stack([x, y, np.cross(x, y)])
    axis = np.cross(y, direction)
    sine, cosine = np.linalg.norm(axis), float(y @ direction)
    if sine < 1e-9:
        # Straight on needs no turn. Straight back is a half turn around Z, as good as any.
        return axes if cosine > 0 else axes * [-1, -1, 1]
    k = _cross_matrix(axis / sine)
    return (np.eye(3) + sine * k + (1 - cosine) * k @ k) @ axes


def _cross_matrix(axis):
    x, y, z = axis
    return np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])


def _unit(vector):
    length = np.linalg.norm(vector)
    return vector / length if length > 1e-12 else np.array([0.0, 1.0, 0.0])


def local_places(skeleton):
    """For every bone, where it starts and how it is turned as seen from its parent: the position
    and the turn as a quaternion (x, y, z, w)."""
    places = []
    for bone, parent in enumerate(PARENTS):
        if parent < 0:
            places.append((skeleton.heads[bone], _quaternion(skeleton.axes[bone])))
            continue
        back = skeleton.axes[parent].T
        offset = skeleton.heads[bone] - skeleton.heads[parent]
        places.append((back @ offset, _quaternion(back @ skeleton.axes[bone])))
    return places


def inverse_bind_matrices(skeleton):
    """What brings a point of the model into the space of each bone, as 4 x 4 matrices."""
    matrices = np.tile(np.eye(4), (len(NAMES), 1, 1))
    matrices[:, :3, :3] = skeleton.axes.transpose(0, 2, 1)
    matrices[:, :3, 3] = -np.einsum("bji,bj->bi", skeleton.axes, skeleton.heads)
    return matrices


def _quaternion(turn):
    """Shepperd's method: divides by the largest of the four values."""
    trace = np.trace(turn)
    candidates = [trace, turn[0, 0], turn[1, 1], turn[2, 2]]
    best = int(np.argmax(candidates))
    if best == 0:
        w = np.sqrt(1 + trace) / 2
        x, y, z = (turn[2, 1] - turn[1, 2], turn[0, 2] - turn[2, 0], turn[1, 0] - turn[0, 1]) / (4 * w)
    else:
        i, j, k = best - 1, best % 3, (best + 1) % 3
        values = np.zeros(3)
        values[i] = np.sqrt(max(1 + 2 * turn[i, i] - trace, 0)) / 2
        values[j] = (turn[j, i] + turn[i, j]) / (4 * values[i])
        values[k] = (turn[k, i] + turn[i, k]) / (4 * values[i])
        w = (turn[k, j] - turn[j, k]) / (4 * values[i])
        x, y, z = values
    quaternion = np.array([x, y, z, w])
    quaternion /= np.linalg.norm(quaternion)
    return quaternion if quaternion[3] >= 0 else -quaternion


# A hand may point this far away from the direction of the forearm (cosine of the angle).
_HAND_BEND = 0.64
# How far the surface is searched for the end of a hand, in lengths of the forearm, and for the end
# of the toes, in lengths of the foot.
_HAND, _SEARCH = 1.0, 1.5
# What counts as the end of a limb is this much nearer to the line straight ahead than to any other bone.
_OWN = 0.5


def fitted(skeleton, body):
    """The skeleton with ends for head, hands and toes that fit the model: `body` is its inside
    (see `voxels`)."""
    ends = {"Head": _end(skeleton, body, "Head", np.array([0.0, 1.0, 0.0]), np.inf, follow=False)}
    for side in ("Left", "Right"):
        forearm = skeleton.direction(f"{side}LowerArm")
        reach = skeleton.length(f"{side}LowerArm") * _HAND
        ends[f"{side}Hand"] = _end(skeleton, body, f"{side}Hand", forearm, reach, follow=True)
        foot = skeleton.tail(f"{side}Foot") - skeleton.head(f"{side}Foot")
        forwards = _unit(foot * [1, 0, 1])
        reach = float(np.linalg.norm(foot)) * _SEARCH
        ends[f"{side}Toes"] = _end(skeleton, body, f"{side}Toes", forwards, reach, follow=False)
    return skeleton.with_ends({name: end for name, end in ends.items() if end is not None})


def _end(skeleton, body, name, ahead, reach, follow):
    """Where the part of the model ends that lies in front of the start of a bone. With `follow`,
    the bone points to the middle of that part, otherwise straight ahead. None if nothing is there."""
    head = skeleton.head(name)
    start = body.at(head[None])
    if start[0] == body.count:
        return None
    limits = np.where(_in_front(skeleton, body, name, ahead, reach), reach, -1.0)
    far, _ = voxels.spread(body, [start], [np.zeros(1)], limits[None])
    part = body.centres(np.isfinite(far[0]) & ~body.added) - head
    if len(part) < 4:
        return None
    direction = ahead
    if follow:
        direction = _unit(part.mean(axis=0))
        bend = float(direction @ ahead)
        if bend < _HAND_BEND:
            aside = _unit(direction - bend * ahead)
            direction = _HAND_BEND * ahead + np.sqrt(1 - _HAND_BEND**2) * aside
    length = float((part @ direction).max()) + body.step / 2
    return head + direction * length if length > 2 * body.step else None


def _in_front(skeleton, body, name, ahead, reach):
    """Which cubes lie in front of the start of a bone and much nearer to the line straight ahead
    than to any other bone. So a hand that lies on a thigh does not take the leg for its fingers."""
    head = skeleton.head(name)
    centres = body.centres()
    line = head + ahead * min(reach, float(np.ptp(centres, axis=0).max()))
    own = voxels.to_lines(centres, head[None], line[None])
    others = [bone for bone in range(1, len(NAMES)) if bone not in (NAMES.index(name), PARENTS[NAMES.index(name)])]
    other = voxels.to_lines(centres, skeleton.heads[others], skeleton.tails[others])
    return ((centres - head) @ ahead > -body.step) & (own <= other * _OWN)
