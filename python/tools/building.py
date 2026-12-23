"""The shapes of building pieces that fit together on a grid.

Everything here is in the space of the finished files: metres, Y points up and the front looks
towards +Z. Each piece is built as if it stood in the corner of the first cell of the grid, which
reaches from 0 to `grid` along X and Z:

- Walls run along X. Their middle is on the line z = 0, so both neighbouring rooms get half of them.
- Floors fill the cell. Their top is at y = 0. Stairs and ramps rise from the front to the back.
- Where a wall, a post and a floor meet, one runs inside the other. Their faces must never lie in
  the same plane there, or both would flicker. That is why the tops of walls, both ends of posts and
  the sides of floors are hollow by some millimetres; their edges still are exactly on the grid. The light
  falls on them as if they were flat.

Texture places are positions on the surface in metres times the repeats per metre. A grid step is a
whole number of repeats, so all pieces continue the pattern of their neighbours.
"""
import math
from dataclasses import dataclass

import numpy as np
from mathutils.geometry import tessellate_polygon

import collision
from geometry import Surface
from protocol import ToolError

DOOR = (1.0, 2.1)
ARCH = (1.2, 2.4)
WINDOW_SHARE, WINDOW_WIDTHS = 0.4, (0.5, 1.8)
SILL = 0.9
SMALLEST_OPENING = (0.6, 1.6)  # what a player still fits through
STEP = 0.18
STEEPEST = 60  # degrees
ARCH_SEGMENTS = 12
HOLLOW = 0.005

X, Y, Z = np.eye(3)
# For each direction that a face can look to: what is right and what is up for somebody who looks at
# it. The front and the back of a wall both are upright, and nothing is mirrored.
UPRIGHT = {"front": (Z, X, Y), "back": (-Z, -X, Y), "right": (X, -Z, Y), "left": (-X, Z, Y),
           "top": (Y, X, -Z), "bottom": (-Y, X, Z)}


@dataclass(frozen=True)
class Grid:
    step: float
    height: float
    thickness: float

    def __post_init__(self):
        sizes = (self.step, self.height, self.thickness)
        if not all(math.isfinite(size) and size > 0 for size in sizes):
            raise ToolError("Grid, height and thickness must be more than 0 metres.", str(sizes))
        if self.thickness > min(self.step, self.height) / 2:
            raise ToolError(
                "The walls and floors are too thick for this grid. Make them thinner, or the grid larger.", str(sizes)
            )

    @property
    def hollow(self):
        return min(HOLLOW, self.thickness / 20)

    @property
    def post(self):
        """A little thicker than a wall, so that the walls end inside."""
        return self.thickness * 1.1 + 0.04


@dataclass(frozen=True)
class Piece:
    surface: Surface  # in Blender's space
    shapes: list  # convex, as points and triangles in Blender's space
    centre: np.ndarray  # the middle of the piece on the ground, from the corner


def build(kind, grid, repeats):
    """A piece by its id. `repeats` is how often the texture repeats within a grid step."""
    mesh = _Mesh(repeats / grid.step)
    shapes, centre = BUILDERS[kind](mesh, grid)
    return Piece(mesh.surface(), [collision.convex(to_blender(points)) for points in shapes], np.array(centre))


def to_blender(points):
    points = np.asarray(points, float)
    return np.stack([points[..., 0], -points[..., 2], points[..., 1]], axis=-1)


class _Mesh:
    """Collects flat faces. Corners that belong together have to be given with equal numbers."""

    def __init__(self, repeats_per_metre):
        self._scale = repeats_per_metre
        self._parts = []

    def face(self, outline, side, start=None, normal=None, hole=()):
        """A flat face. Its texture lies as on a wall in the grid, or so that it continues the front
        at `start`, a corner of the face on the edge to the front."""
        points = np.array([*outline, *hole], float)
        facing, right, up = UPRIGHT[side]
        places = np.column_stack([points @ right, points @ up])
        if start is not None:
            start = np.array(start, float)
            places += start[:2] - [start @ right, start @ up]
        triangles = _triangles(outline, hole, facing if normal is None else normal)
        self.triangles(points, triangles, facing if normal is None else normal, places)

    def strip(self, outline, places, normals):
        """A face with four corners and its own places in the texture, in metres."""
        outline = np.array(outline, float)
        normals = np.broadcast_to(np.asarray(normals, float), (4, 3))
        self.triangles(outline, _triangles(outline, (), normals.mean(axis=0)), normals, np.array(places, float))

    def triangles(self, points, triangles, normals, places):
        self._parts.append((points, triangles, np.broadcast_to(normals, points.shape), places))

    def surface(self):
        starts = np.cumsum([0] + [len(part[0]) for part in self._parts[:-1]])
        return Surface(
            to_blender(np.concatenate([part[0] for part in self._parts])).astype(np.float32),
            (np.concatenate([part[3] for part in self._parts]) * self._scale).astype(np.float32),
            to_blender(np.concatenate([part[2] for part in self._parts])).astype(np.float32),
            np.concatenate([part[1] + start for part, start in zip(self._parts, starts)]).astype(np.uint32),
        )


def _triangles(outline, hole, normal):
    """Splits a flat face without any new corners, which would leave cracks next to the neighbour."""
    outlines = [outline, hole] if len(hole) else [outline]
    points = np.array([*outline, *hole], float)
    triangles = np.array(tessellate_polygon([[tuple(point) for point in part] for part in outlines]))
    a, b, c = (points[triangles[:, corner]] for corner in range(3))
    backwards = np.cross(b - a, c - a) @ normal < 0
    triangles[backwards] = triangles[backwards][:, ::-1]
    return triangles


# Walls


def _wall(mesh, grid):
    return _solid_wall(mesh, grid, grid.step)


def _half_wall(mesh, grid):
    return _solid_wall(mesh, grid, grid.step / 2)


def _solid_wall(mesh, grid, length):
    _wall_faces(mesh, grid, [(0, 0), (length, 0), (length, grid.height), (0, grid.height)])
    return [_box(grid, 0, length, 0, grid.height)], (length / 2, 0, 0)


def _doorway(mesh, grid):
    (left, right), top = _opening(grid, "doorway", *DOOR)
    length, height = grid.step, grid.height
    _wall_faces(mesh, grid, [
        (0, 0), (left, 0), (left, top), (right, top), (right, 0), (length, 0), (length, height), (0, height),
    ])
    return [
        _box(grid, 0, left, 0, height), _box(grid, right, length, 0, height), _box(grid, left, right, top, height),
    ], (length / 2, 0, 0)


def _archway(mesh, grid):
    (left, right), top = _opening(grid, "archway", *ARCH)
    length, height = grid.step, grid.height
    radius = (right - left) / 2
    angles = np.linspace(math.pi, 0, ARCH_SEGMENTS + 1)[1:-1]
    arch = [(length / 2 + radius * math.cos(a), top - radius + radius * math.sin(a)) for a in angles]
    arch = [(left, top - radius), *arch, (right, top - radius)]
    _wall_faces(mesh, grid, [
        (0, 0), (left, 0), *arch, (right, 0), (length, 0), (length, height), (0, height),
    ], arch=arch)
    # Between the round edge and the top, one shape for each segment follows the edge exactly.
    above = [
        [(x, y, z) for x, low in (first, second) for y in (low, height) for z in _sides(grid)]
        for first, second in zip(arch, arch[1:])
    ]
    return [_box(grid, 0, left, 0, height), _box(grid, right, length, 0, height), *above], (length / 2, 0, 0)


def _window(mesh, grid):
    wanted = min(max(grid.step * WINDOW_SHARE, WINDOW_WIDTHS[0]), WINDOW_WIDTHS[1])
    (left, right), top = _opening(grid, "window", wanted, DOOR[1], WINDOW_WIDTHS[0])
    length, height = grid.step, grid.height
    _wall_faces(
        mesh, grid, [(0, 0), (length, 0), (length, height), (0, height)],
        hole=[(left, SILL), (left, top), (right, top), (right, SILL)],
    )
    return [
        _box(grid, 0, left, 0, height), _box(grid, right, length, 0, height),
        _box(grid, left, right, top, height), _box(grid, left, right, 0, SILL),
    ], (length / 2, 0, 0)


def _opening(grid, name, width, top, narrowest=SMALLEST_OPENING[0]):
    """Where an opening in the middle of a wall begins and ends, and its upper edge. It leaves room
    for the posts at both ends and for the floor above."""
    width = min(width, grid.step - grid.post - 0.1)
    top = min(top, grid.height - max(grid.thickness, 0.1) - 0.1)
    if width < narrowest or top < SMALLEST_OPENING[1]:
        article = "An" if name[0] in "aeiou" else "A"
        raise ToolError(
            f"{article} {name} does not fit into these walls. Choose a larger grid, a greater height or thinner walls, "
            f"or leave the {name} out.",
            f"{width:.2f} x {top:.2f} m would be left",
        )
    return ((grid.step - width) / 2, (grid.step + width) / 2), top


def _sides(grid):
    return (-grid.thickness / 2, grid.thickness / 2)


def _box(grid, left, right, low, high):
    return [(x, y, z) for x in (left, right) for y in (low, high) for z in _sides(grid)]


def _wall_faces(mesh, grid, outline, hole=(), arch=()):
    """Gives a wall its thickness. Seen from the front, the outline runs counter-clockwise around it,
    a hole the other way round."""
    back, front = _sides(grid)
    length, height = outline[-2]
    mesh.face([(x, y, front) for x, y in outline], "front", hole=[(x, y, front) for x, y in hole])
    mesh.face([(x, y, back) for x, y in outline], "back", hole=[(x, y, back) for x, y in hole])

    # The hollow top as seen from the end of the wall, from the front to the back.
    deep = grid.hollow
    top = [(height, front), (height - deep, front - deep), (height - 2 * deep, 0),
           (height - deep, back + deep), (height, back)]
    for (y1, z1), (y2, z2) in zip(top, top[1:]):
        mesh.face([(0, y1, z1), (length, y1, z1), (length, y2, z2), (0, y2, z2)], "top", start=(0, height, front))

    edges = [*zip(outline, [*outline[1:], outline[0]]), *zip(hole, [*hole[1:], *hole[:1]])]
    for (x1, y1), (x2, y2) in edges:
        if y1 == y2 == height or (x1, y1) in arch and (x2, y2) in arch:
            continue
        # The wall is to the left of its outline, so this side looks to the right.
        side = {(0, 1): "right", (0, -1): "left", (1, 0): "bottom", (-1, 0): "top"}[
            (int(np.sign(x2 - x1)), int(np.sign(y2 - y1)))]
        ends = [(x1, y1, front), (x1, y1, back), (x2, y2, back), (x2, y2, front)]
        if height in (y1, y2):
            ends = [(x1, 0, front), *((x1, y, z) for y, z in top), (x1, 0, back)]
        mesh.face(ends, side, start=(x1, y1, front))
    if arch:
        _arch_faces(mesh, grid, np.array(arch))


def _arch_faces(mesh, grid, arch):
    """The round inside. Both halves continue the pattern of the side below them and meet at the top."""
    back, front = _sides(grid)
    middle = np.array([arch[:, 0].mean(), arch[0, 1]])
    normals = np.column_stack([(middle - arch) / np.linalg.norm(middle - arch, axis=1)[:, None], np.zeros(len(arch))])
    segment = np.linalg.norm(arch[1] - arch[0])
    for number, (first, second) in enumerate(zip(arch, arch[1:])):
        if number < ARCH_SEGMENTS / 2:
            edge, inwards = arch[0], 1
            ups = arch[0, 1] + segment * np.array([number, number + 1])
        else:
            edge, inwards = arch[-1], -1
            ups = arch[0, 1] + segment * (ARCH_SEGMENTS - np.array([number, number + 1]))
        across = [edge[0], edge[0] + inwards * grid.thickness]
        mesh.strip(
            [(*first, front), (*first, back), (*second, back), (*second, front)],
            [(across[0], ups[0]), (across[1], ups[0]), (across[1], ups[1]), (across[0], ups[1])],
            [normals[number], normals[number], normals[number + 1], normals[number + 1]],
        )


def _post(mesh, grid):
    half, height, deep = grid.post / 2, grid.height, grid.hollow / 2
    ring = [(-half, half), (half, half), (half, -half), (-half, -half)]
    inner = [(x - math.copysign(deep, x), z - math.copysign(deep, z)) for x, z in ring]
    for number, side in enumerate(("front", "right", "back", "left")):
        (x1, z1), (x2, z2) = ring[number], ring[(number + 1) % 4]
        mesh.face([(x1, 0, z1), (x2, 0, z2), (x2, height, z2), (x1, height, z1)], side)
    # Less hollow than the walls that end inside, so that these stay hidden.
    for side, y, inside in (("top", height, height - deep), ("bottom", 0, deep)):
        start = (-half, y, half)
        mesh.face([(x, inside, z) for x, z in inner], side, start=start)
        for number in range(4):
            (x1, z1), (x2, z2) = ring[number], ring[(number + 1) % 4]
            (x3, z3), (x4, z4) = inner[(number + 1) % 4], inner[number]
            mesh.face([(x1, y, z1), (x2, y, z2), (x3, inside, z3), (x4, inside, z4)], side, start=start)
    return [[(x, y, z) for x, z in ring for y in (0, height)]], (0, 0, 0)


# Floors, stairs and ramps


def _floor(mesh, grid):
    step, low, deep = grid.step, -grid.thickness, grid.hollow * 2
    ring = [(0, step), (step, step), (step, 0), (0, 0)]
    inner = [(x + math.copysign(deep, step / 2 - x), z + math.copysign(deep, step / 2 - z)) for x, z in ring]
    mesh.face([(x, 0, z) for x, z in ring], "top")
    mesh.face([(x, low, z) for x, z in ring], "bottom")
    for number, side in enumerate(("front", "right", "back", "left")):
        (x1, z1), (x2, z2) = ring[number], ring[(number + 1) % 4]
        (x3, z3), (x4, z4) = inner[(number + 1) % 4], inner[number]
        for y in (0, low):
            mesh.face([(x1, y, z1), (x2, y, z2), (x3, low / 2, z3), (x4, low / 2, z4)], side)
    return [[(x, y, z) for x, z in ring for y in (low, 0)]], (step / 2, 0, step / 2)


def angle(kind, step, height):
    """How steep the way up is for a character, in degrees."""
    run = step - step / round(height / STEP) if kind == "stairs" else step
    return math.degrees(math.atan2(height, run))


def _stairs(mesh, grid):
    count = round(grid.height / STEP)
    rise, depth = grid.height / count, grid.step / count
    steps = [(grid.step - number * depth, number * rise) for number in range(count)] + [(0.0, grid.height)]
    # A wall next to the stairs may end where they begin.
    path = grid.hollow
    steps[0] = (grid.step - path, 0.0)
    profile = [steps[0]]
    for (front, low), (back, high) in zip(steps, steps[1:]):
        _slope(mesh, grid, (front, low), (front, high), path)
        _slope(mesh, grid, (front, high), (back, high), path + rise)
        path += rise + front - back
        profile += [(front, high), (back, high)]
    # A character walks over a slope, not over the steps. Like the stairs, it begins at the floor
    # below and reaches the floor above where the last step does.
    return _below_stairs(mesh, grid, "stairs", profile, [(grid.step, 0), (depth, grid.height), (0, grid.height)])


def _ramp(mesh, grid):
    profile = [(grid.step, 0.0), (0.0, grid.height)]
    _slope(mesh, grid, *profile, 0.0)
    return _below_stairs(mesh, grid, "ramp", profile, profile)


def _slope(mesh, grid, low, high, path):
    """A strip across the whole width, from one place (z, y) up to another. The pattern follows the
    way up, which is `path` metres long until here, and continues the floor in front."""
    (z1, y1), (z2, y2) = low, high
    length = math.hypot(z1 - z2, y2 - y1)
    mesh.strip(
        [(0, y1, z1), (grid.step, y1, z1), (grid.step, y2, z2), (0, y2, z2)],
        [(0, path), (grid.step, path), (grid.step, path + length), (0, path + length)],
        (0, (z1 - z2) / length, (y2 - y1) / length),
    )


def _below_stairs(mesh, grid, kind, profile, walkable):
    """Closes stairs or a ramp: the sides, the end at the floor above and the slanted lower side.
    Places in both outlines are (z, y)."""
    step, height = grid.step, grid.height
    if (degrees := angle(kind, step, height)) > STEEPEST:
        raise ToolError(
            "Stairs and ramps would be too steep, because they are one grid step long. Choose a larger grid or a "
            "smaller height, or leave them out.",
            f"{degrees:.0f} degrees",
        )
    # As thick as a floor, but never so thick that nothing is left of the slant.
    thick = min(grid.thickness * math.hypot(step, height) / step, height * 0.8)
    foot, end = (step * (1 - thick / height), 0.0), (0.0, height - thick)
    # The sides: a triangle for each step, and below them a fan around the foot. A general way to
    # split them fails where all steps are in one line.
    slope = [profile[0], profile[-1]] if kind == "ramp" else profile[::2]
    parts = [profile[start : start + 3] for start in range(0, len(profile) - 2, 2)]
    parts += [(low, high, foot) for low, high in zip(slope, slope[1:])] + [(slope[-1], end, foot)]
    for x, side in ((0, "left"), (step, "right")):
        for part in parts:
            mesh.face([(x, y, z) for z, y in part], side)
    mesh.face([(0, height, 0), (step, height, 0), (step, end[1], 0), (0, end[1], 0)], "back")
    front = profile[0][0]
    mesh.face([(0, 0, front), (step, 0, front), (step, 0, foot[0]), (0, 0, foot[0])], "bottom")
    length = math.hypot(foot[0], end[1])
    mesh.strip(
        [(step, foot[1], foot[0]), (0, foot[1], foot[0]), (0, end[1], end[0]), (step, end[1], end[0])],
        [(-step, 0), (0, 0), (0, length), (-step, length)],
        (0, -foot[0] / length, -end[1] / length),
    )
    return [[(x, y, z) for x in (0, step) for z, y in [*walkable, end, foot]]], (step / 2, 0, step / 2)


BUILDERS = {
    "wall": _wall, "half_wall": _half_wall, "doorway": _doorway, "archway": _archway, "window": _window,
    "post": _post, "floor": _floor, "stairs": _stairs, "ramp": _ramp,
}
# Made of the floors' material.
OF_FLOOR = ("floor", "stairs", "ramp")
