"""Which bones every point of the surface follows, and how much.

Each bone has a core: lines inside the part of the body that it carries. A point belongs to the bone
whose core is nearest, measured through the inside of the body (see `voxels`), and shares itself
with the others where their cores are almost as near. `surface` evens the result out along the
surface and carries it over to the simpler levels of detail.
"""
import numpy as np

import voxels
from skeleton import NAMES, PARENTS

# Cubes along the longest side of the model.
RESOLUTION = 128
# A point is looked up this many cubes below the surface. So two parts that touch each other, like
# the legs, stay apart: below their surfaces they are further from each other.
INSET = 1.0
# A bone that lies in front of the surface counts as this many cubes further away, but only where
# the body is at least `THICK` cubes thick: both sides of a thin cloth have to go the same way.
BEHIND, THICK = 6.0, 3.0
# The ways through the cubes are up to this much longer than the straight line, plus one cube.
DETOUR = 1.1
# The zone in which two bones share the surface, as a share of the thinner of the two parts: from
# hard (armour, machines) to soft.
HARD, SOFT = 0.1, 0.9
# Head, hands and feet are stiff: the zones that they share with other bones are this much narrower.
_FIRM = {"Head": 0.5, "Hand": 0.5, "Foot": 0.6, "Toes": 0.6}
# No bone gets less of a point than this.
LEAST = 0.02
INFLUENCES = 4

# Lines across the trunk, as shares of its half width: the trunk is wide, so its bones are plates.
_PLATE = (-1, -0.5, 0, 0.5, 1)
# The plates reach this share of the way out to the shoulders.
_CHEST_WIDTH = 0.45
# The core of the neck ends here, as a share of its length. With the pull of the head, the border
# between the two lies well below the chin, so that the whole face is rigid.
_NECK_END = 0.5
# Distances from these bones count only this much. So what is far from all bones (a beard, long
# hair, large ears, a hat, a cape) follows the head or the back rather than an arm.
_PULLS = {"Head": 0.7, "Spine": 0.85, "Chest": 0.85, "UpperChest": 0.85}
# The plate of the upper chest ends this far up the way to the neck, below the collar bones.
_CHEST_TOP = 0.6


class Binding:
    """The distances from the cores of all bones, ready to be asked at any point."""

    def __init__(self, skeleton, body, softness):
        self._body = body
        self._cores = [_core(skeleton, name) for name in NAMES[1:]]
        self._pulls = np.array([_by_ending(_PULLS, name) for name in NAMES[1:]])
        self._firm = np.array([_by_ending(_FIRM, name) for name in NAMES[1:]])
        self._joined = _joined()
        self._share = HARD + (SOFT - HARD) * softness
        cubes = [_near(body, *core) for core in self._cores]
        values = [voxels.to_lines(body.centres(found), *core) for found, core in zip(cubes, self._cores)]

        # First a rough answer for all bones at once. It tells how far each bone has to be followed.
        nearest, origin = voxels.spread(body, [np.concatenate(cubes)], [np.concatenate(values)])
        owner = np.repeat(np.arange(len(cubes)), [len(found) for found in cubes])[origin[0]]
        self._reached = np.isfinite(nearest[0])
        counted = body.on_surface & self._reached
        lengths = np.array([skeleton.length(name) for name in NAMES[1:]])
        reach = self._share * _sizes(nearest[0], owner, counted, lengths) * 1.5
        limits = (self._pulls.max() * nearest + reach[:, None]) / self._pulls[:, None] * DETOUR + 2 * body.step
        far, _ = voxels.spread(body, cubes, values, limits)
        self._far = far * self._pulls[:, None]
        self._sizes = _sizes(self._far.min(axis=0), self._far.argmin(axis=0), counted, lengths)

    def at(self, points, normals, facing):
        """The share of every bone (columns, in the order of `NAMES`) in every point (rows), how
        far each point is from the core of its nearest bone, and which points are in a loose part,
        without a connection to any bone. `facing` is the way the surface faces at large around
        each point, or nothing."""
        below = points - normals * (INSET * self._body.step)
        deep = self._body.at(points - facing * (THICK * self._body.step)) < self._body.count
        shares, thickness, loose = self._shares(below, facing * deep[:, None])
        result = np.zeros((len(points), len(NAMES)))
        result[:, 1:] = shares
        return result, thickness, loose

    def _shares(self, places, facing):
        straight, towards = zip(*[voxels.to_lines(places, *core, directions=True) for core in self._cores])
        straight, towards = np.column_stack(straight) * self._pulls, np.stack(towards, axis=1)
        inside = self._inside(places)
        # A way through the cubes that is hardly longer than the straight line is the straight line.
        # Where no way leads at all, a place is in a loose part: the straight line has to do too.
        detour = inside / DETOUR - self._body.step * self._pulls
        distance = np.where(np.isnan(inside), straight, np.maximum(straight, detour))
        # A bone in front of the surface instead of behind it belongs to another part that lies
        # against this one, like a hand on a thigh.
        distance = distance + self._in_front(distance, towards, facing)
        shares = _fade(self._behind(distance, straight, towards) / self._zones(distance, straight))
        thickness = (straight / self._pulls).min(axis=1)
        return shares / shares.sum(axis=1, keepdims=True), thickness, np.isnan(inside[:, 0])

    def _in_front(self, distance, towards, facing):
        """How much further away the bones count that lie in front of the surface instead of behind
        it: they belong to another part that lies against this one, like a hand on a thigh. Such a
        bone is never nearer than the nearest bone behind the surface, unless the two are joined."""
        outside = np.clip(-2 * np.einsum("pbk,pk->pb", towards, facing), 0, 1)
        behind = np.where(outside < 0.5, distance, np.inf)
        least = behind.min(axis=1, keepdims=True)
        # Two bones can be the nearest at once, like both collar bones in the middle of the back.
        nearest = np.isfinite(least) & (behind <= least * (1 + 1e-6))
        apart = nearest.astype(float) @ self._joined == 0
        least = np.where(np.isfinite(least), least, 0)
        return apart * outside * np.maximum(least, self._pulls * (BEHIND * self._body.step))

    def _inside(self, places):
        """The length of the way through the solid from every bone to every place: infinite if it
        is too long to matter, and no number at all where the solid has no connection to any bone."""
        cubes, counts = self._body.around(places)
        known = np.append(self._reached, False)[cubes]
        counts = counts * known
        total = counts.sum(axis=1, keepdims=True)
        with np.errstate(invalid="ignore", divide="ignore"):
            counts = counts / total
            lengths = [np.where(counts > 0, np.append(far, np.inf)[cubes], 0) for far in self._far]
            inside = np.column_stack([(length * counts).sum(axis=1) for length in lengths])
        return np.where(total > 0, inside, np.nan)

    def _behind(self, distance, straight, towards):
        """How far every point lies behind the border between its nearest bone and each other bone.

        Only the distances are known, so the place of the border is estimated from how quickly the
        difference of two distances grows. Where two bones meet in a straight line, it does not grow
        at all at first, but with the square of the way: there the thickness of the limb decides.
        """
        nearest = distance.argmin(axis=1)
        rows = np.arange(len(distance))
        more = distance - distance[rows, nearest][:, None]
        pulls = self._pulls[nearest][:, None]
        growth = np.linalg.norm(towards * self._pulls[:, None] - (towards[rows, nearest] * pulls)[:, None], axis=2)
        thickness = straight.min(axis=1, keepdims=True).clip(1e-9)
        with np.errstate(invalid="ignore"):
            behind = 2 * more / (growth + np.sqrt(growth**2 + 2 * pulls**2 * more / thickness))
        return np.where(more > 0, np.nan_to_num(behind, nan=np.inf), 0)

    def _zones(self, distance, straight):
        """How far behind the border a bone still has a share of a point."""
        thickness = straight.min(axis=1, keepdims=True)
        firmness = np.minimum(self._firm[None], self._firm[distance.argmin(axis=1)][:, None])
        return self._share * firmness * np.minimum(self._sizes[None], thickness).clip(1e-6)


def _joined():
    """1 for every pair of bones that are the same or parent and child, 0 for the others."""
    parents = np.array(PARENTS[1:]) - 1
    bones = np.arange(len(parents))
    joined = (bones[:, None] == bones) | (parents[:, None] == bones) | (parents == bones[:, None])
    return joined.astype(float)


def _by_ending(table, name):
    """The value for a bone from a table that knows left and right bones by their common ending."""
    return next((value for ending, value in table.items() if name.endswith(ending)), 1.0)


def _fade(position):
    """1 at the border between two bones, 0 at the end of the zone that they share, so that both
    have the same share at the border and the nearer one has all of the point from the end on."""
    x = np.clip(position, 0, 1)
    smooth = x * x * (3 - 2 * x)
    return (1 - smooth) / (1 + smooth)


def _sizes(nearest, owner, counted, lengths):
    """How thick the part of every bone is: the usual distance from its core to its surface. No more
    than the bone is long, or it would share the surface with bones beyond its neighbours."""
    sizes = np.full(len(lengths), np.nan)
    for bone in range(len(lengths)):
        own = counted & (owner == bone)
        if own.sum() >= 8:
            sizes[bone] = np.median(nearest[own])
    usual = np.nanmedian(sizes) if np.isfinite(sizes).any() else 1.0
    return np.minimum(np.where(np.isfinite(sizes), sizes, usual), lengths)


def _near(body, starts, ends):
    """The cubes of the solid that touch the lines or lie next to them."""
    points = np.concatenate([voxels.on_line(start, end, body.step / 2) for start, end in zip(starts, ends)])
    shifts = np.array([[x, y, z] for x in (-1, 0, 1) for y in (-1, 0, 1) for z in (-1, 0, 1)]) * body.step
    found = np.unique(body.at((points[:, None] + shifts).reshape(-1, 3)))
    return found[found < body.count]


def _core(skeleton, name):
    """The lines of a bone: their starts and their ends."""
    head, tail = skeleton.head(name), skeleton.tail(name)
    lines = [(head, tail)]
    if name in ("Hips", "Spine", "Chest", "UpperChest"):
        lines = _plate(skeleton, name)
    elif name == "Neck":
        lines = [(head, head + (tail - head) * _NECK_END)]
    elif name.endswith("Foot"):
        # The heel belongs to the foot, although it lies behind the end of the shin.
        ground = skeleton.head("Root")[1]
        lines.append((head, np.array([head[0], ground, head[2]])))
    starts, ends = zip(*lines)
    return np.array(starts), np.array(ends)


def _plate(skeleton, name):
    """Upright lines from the lower to the upper end of a bone of the trunk, spread over its width."""
    hips, neck = skeleton.head("Hips"), skeleton.head("Neck")
    left_hip, right_hip = skeleton.head("LeftUpperLeg"), skeleton.head("RightUpperLeg")
    at_hips = (left_hip - right_hip) / 2
    at_shoulders = (skeleton.head("LeftUpperArm") - skeleton.head("RightUpperArm")) / 2 * _CHEST_WIDTH

    def width(point):
        """Half the width of the plate at the height of a point."""
        height = np.clip((point[1] - hips[1]) / max(neck[1] - hips[1], 1e-9), 0, 1)
        return at_hips + (at_shoulders - at_hips) * height

    low, high = skeleton.head(name), skeleton.tail(name)
    if name == "UpperChest":
        high = low + (high - low) * _CHEST_TOP
    if name == "Hips":
        # Down to the line between the two joints of the legs.
        return [((left_hip + right_hip) / 2 + at_hips * share, high + width(high) * share) for share in _PLATE]
    return [(low + width(low) * share, high + width(high) * share) for share in _PLATE]


def strongest(shares):
    """The `INFLUENCES` bones with the largest shares of every point: their numbers and their
    shares, which add up to 1."""
    shares = np.where(shares >= LEAST, shares, 0)
    order = np.argsort(-shares, axis=1, kind="stable")[:, :INFLUENCES]
    kept = np.take_along_axis(shares, order, axis=1)
    kept = (kept / kept.sum(axis=1, keepdims=True)).astype(np.float32)
    # The rounding error goes to the largest share, so that the sum is as close to 1 as it can be.
    kept[:, 0] += 1 - kept.sum(axis=1, dtype=np.float32)
    return np.where(kept > 0, order, 0).astype(np.uint8), kept
