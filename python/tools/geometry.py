"""Triangle surfaces as numpy arrays: clean-up, levels of detail and measuring."""
import ctypes
import math
from dataclasses import dataclass, replace
from pathlib import Path

import bpy
import numpy as np
from mathutils.bvhtree import BVHTree

# Vertices closer than this share of the model's size are one vertex.
WELD_DISTANCE = 1e-6
# Loose parts below both limits are crumbs that the generator left behind.
CRUMB_TRIANGLES = 20
CRUMB_SIZE = 0.02
# How far meshoptimizer may move the surface, as a share of the model's size. See `simplify`.
CAREFUL_ERROR = 0.004
# meshopt_SimplifyPermissive: may join texture seams.
SIMPLIFY_PERMISSIVE = 1 << 5
# Places per triangle at which the normals of a level are compared with the full surface.
SAMPLES = 3
# A texture coordinate belongs to another part of the model when it leads this far away.
MAX_DRIFT = 0.02


@dataclass(frozen=True)
class Surface:
    """Vertices on both sides of a texture seam are separate, but at exactly the same position."""

    positions: np.ndarray  # float32, n x 3
    uvs: np.ndarray  # float32, n x 2
    normals: np.ndarray  # float32, n x 3
    triangles: np.ndarray  # uint32, m x 3

    @property
    def count(self):
        return len(self.triangles)

    def points(self):
        """Distinct positions, and the position that each vertex uses."""
        points, index = np.unique(self.positions, axis=0, return_inverse=True)
        return points, index.reshape(-1)

    def size(self):
        return np.ptp(self.positions, axis=0)


def from_objects(objects):
    """All meshes as one surface."""
    parts = [_from_object(thing) for thing in objects]
    starts = np.cumsum([0] + [len(part.positions) for part in parts[:-1]])
    return Surface(
        np.concatenate([part.positions for part in parts]),
        np.concatenate([part.uvs for part in parts]),
        np.concatenate([part.normals for part in parts]),
        np.concatenate([part.triangles + start for part, start in zip(parts, starts)]).astype(np.uint32),
    )


def _from_object(thing):
    mesh = thing.data
    mesh.transform(thing.matrix_world)
    mesh.calc_loop_triangles()
    corner_vertices = _read(mesh.loops, "vertex_index", 1, np.int32).reshape(-1)
    return _without_duplicates(
        _read(mesh.vertices, "co", 3)[corner_vertices],
        _read(mesh.uv_layers.active.data, "uv", 2),
        _read(mesh.corner_normals, "vector", 3),
        _read(mesh.loop_triangles, "loops", 3, np.int32),
    )


def _read(collection, attribute, width, kind=np.float32):
    values = np.empty(len(collection) * width, kind)
    collection.foreach_get(attribute, values)
    return values.reshape(-1, width)


def _without_duplicates(positions, uvs, normals, triangles):
    """Merges vertices that agree in everything, and drops the unused ones."""
    corners = triangles.reshape(-1)
    keys = np.column_stack([positions, uvs.round(6), normals.round(3)])[corners]
    _, first, index = np.unique(keys, axis=0, return_index=True, return_inverse=True)
    used = corners[first]
    return Surface(positions[used], uvs[used], normals[used], index.reshape(-1, 3).astype(np.uint32))


def clean(surface):
    """Closes tiny gaps between vertices, and removes empty triangles and crumbs."""
    step = max(float(surface.size().max()) * WELD_DISTANCE, 1e-12)
    grid = np.round(surface.positions / step).astype(np.int64)
    _, first, point = np.unique(grid, axis=0, return_index=True, return_inverse=True)
    point = point.reshape(-1)
    positions = surface.positions[first[point]]

    corners = point[surface.triangles]
    solid = (
        (corners[:, 0] != corners[:, 1]) & (corners[:, 1] != corners[:, 2]) & (corners[:, 2] != corners[:, 0])
    )
    keep = solid & ~_crumbs(positions, surface.triangles, corners, len(first))
    return _without_duplicates(positions, surface.uvs, surface.normals, surface.triangles[keep])


def _crumbs(positions, triangles, corners, point_count):
    """Marks the triangles of small loose parts. The largest part always stays."""
    part = _parts(corners, point_count)[corners[:, 0]]
    _, part, counts = np.unique(part, return_inverse=True, return_counts=True)
    low = np.full((len(counts), 3), np.inf)
    high = -low
    for corner in range(3):
        np.minimum.at(low, part, positions[triangles[:, corner]])
        np.maximum.at(high, part, positions[triangles[:, corner]])
    limit = float(np.ptp(positions, axis=0).max()) * CRUMB_SIZE
    small = (counts < CRUMB_TRIANGLES) & ((high - low).max(axis=1) < limit)
    small[counts.argmax()] = False
    return small[part]


def _parts(corners, point_count):
    """Gives all points of a connected part the same number."""
    label = np.arange(point_count)
    while True:
        lowest = label[corners].min(axis=1)
        merged = label.copy()
        np.minimum.at(merged, corners.reshape(-1), np.repeat(lowest, 3))
        merged = merged[merged]
        if np.array_equal(merged, label):
            return label
        label = merged


def is_closed(corners):
    """Whether the surface has no holes. Where parts only touch, an edge has four triangles."""
    edges = np.sort(np.concatenate([corners[:, [0, 1]], corners[:, [1, 2]], corners[:, [2, 0]]]), axis=1)
    _, counts = np.unique(edges, axis=0, return_counts=True)
    return bool((counts % 2 == 0).all())


def tilted(surface, degrees):
    """Leans the top towards the front, which is where Y is low in Blender."""
    sine, cosine = _sine_cosine(degrees)
    return _rotated(surface, np.array([[1, 0, 0], [0, cosine, -sine], [0, sine, cosine]]))


def turned(surface, degrees):
    """Turns counter-clockwise, seen from above."""
    sine, cosine = _sine_cosine(degrees)
    return _rotated(surface, np.array([[cosine, -sine, 0], [sine, cosine, 0], [0, 0, 1]]))


def _sine_cosine(degrees):
    angle = math.radians(degrees % 360)
    return math.sin(angle), math.cos(angle)


def _rotated(surface, turn):
    return replace(
        surface,
        positions=(surface.positions @ turn.T).astype(np.float32),
        normals=(surface.normals @ turn.T).astype(np.float32),
    )


def simplify(surface, limit):
    """Reduces a surface to `limit` triangles, or to more if it would fall apart before that.

    Two methods, chosen by comparing renders: meshoptimizer respects the texture seams and is
    clearly sharper as long as it changes little, but it cannot get past the seams and spoils thin
    parts when it is forced to. Blender's collapse takes over from there; it keeps wires intact.
    """
    if surface.count > limit:
        surface = _optimise(surface, limit, CAREFUL_ERROR)
    return surface if surface.count <= limit else collapse(surface, limit)


def simplify_by_force(surface, limit):
    """Reduces a surface to at most `limit` triangles, whatever that does to its looks."""
    start = limit
    while (reduced := simplify(surface, start)).count > start:
        start *= 2  # it fell apart: take the last good state instead
    return reduced if reduced.count <= limit else _optimise(reduced, limit, 1e10, SIMPLIFY_PERMISSIVE)


def _optimise(surface, limit, error, options=0):
    """meshoptimizer, which comes with Blender. Moves the vertices to where they fit best."""
    library = ctypes.CDLL(str(Path(bpy.utils.resource_path("LOCAL")).parent / "lib/libmeshoptimizer.so"))
    simplify_with_update = library.meshopt_simplifyWithUpdate
    size, pointer = ctypes.c_size_t, ctypes.c_void_p
    simplify_with_update.restype = size
    simplify_with_update.argtypes = [
        pointer, size,  # triangles
        pointer, size, size,  # positions
        pointer, size, pointer, size,  # normals and texture coordinates with their weights
        pointer,  # locked vertices
        size, ctypes.c_float, ctypes.c_uint, pointer,  # target, error limit, options, resulting error
    ]

    triangles = surface.triangles.reshape(-1).copy()
    positions = surface.positions.copy()
    extras = np.column_stack([surface.normals, surface.uvs])
    weights = np.array([0.1, 0.1, 0.1, 1.0, 1.0], np.float32)
    count = simplify_with_update(
        triangles.ctypes.data, triangles.size,
        positions.ctypes.data, len(positions), positions.strides[0],
        extras.ctypes.data, extras.strides[0], weights.ctypes.data, weights.size,
        None,
        limit * 3, error, options, None,
    )
    return _finished(positions, extras[:, 3:], extras[:, :3], triangles[:count].reshape(-1, 3))


def collapse(surface, limit):
    """Blender's edge collapse. Never opens a closed surface."""
    thing = bpy.data.objects.new("collapse", to_mesh(surface, "collapse"))
    bpy.context.scene.collection.objects.link(thing)
    modifier = thing.modifiers.new("collapse", "DECIMATE")
    modifier.ratio = limit / surface.count
    modifier.use_collapse_triangulate = True
    result = thing.evaluated_get(bpy.context.evaluated_depsgraph_get())
    reduced = _from_object(result)
    bpy.data.meshes.remove(thing.data)
    return _finished(reduced.positions, reduced.uvs, reduced.normals, reduced.triangles)


def _finished(positions, uvs, normals, triangles):
    """Both methods can overshoot the texture a little, shorten normals and fold triangles."""
    surface = _without_duplicates(positions, uvs.clip(0, 1), _unit(normals).astype(np.float32), triangles)
    return replace(surface, triangles=surface.triangles[~_folded(surface)])


def _folded(surface):
    """Marks triangles that lie back to back on the same three points. They enclose nothing, and
    Blender would keep only one of the two."""
    corners = np.sort(surface.points()[1][surface.triangles], axis=1)
    _, index, counts = np.unique(corners, axis=0, return_inverse=True, return_counts=True)
    return counts[index.reshape(-1)] > 1


def match_normals(level, source):
    """Gives a simplified surface the normals with which it looks most like its source.

    The normal map was made for the normals of the source, and both share their texture coordinates.
    So the normals are fitted to those of the source at the same places of the texture, all over the
    triangles. The vertices alone are not enough: a large triangle needs the average around them.
    """
    level = _without_duplicates(level.positions, level.uvs, np.zeros_like(level.normals), level.triangles)
    corners = level.positions[level.triangles].astype(float)
    across = np.cross(corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0])
    areas = np.linalg.norm(across, axis=1)

    # Random places on every triangle, more on large ones. Always the same ones for equal input.
    amounts = np.ceil(areas / max(areas.mean(), 1e-30) * SAMPLES).astype(int).clip(SAMPLES)
    triangle = np.repeat(np.arange(level.count), amounts)
    shares = np.random.default_rng(1).dirichlet((1, 1, 1), len(triangle))
    vertices = level.triangles[triangle]
    lookup = _NormalLookup(source)
    wanted, known = lookup.at(_mix(level.uvs[vertices], shares), _mix(corners[triangle], shares))
    weights = (areas / max(areas.mean(), 1e-30) / amounts)[triangle] * known

    def spread(values):
        """Adds up the values of the places at the vertices around them."""
        parts = values[:, None] * shares[..., None] * weights[:, None, None]
        return _add_up(vertices, parts, len(level.positions))

    # Where nothing else is known, the direction of the triangles themselves decides.
    start, found = lookup.at(level.uvs, level.positions)
    plain = _add_up(level.triangles, np.repeat(across[:, None], 3, axis=1), len(level.positions))
    start = np.where(found[:, None], start, _unit(plain))
    firmness = 0.03
    normals = _solve(
        lambda guess: spread(_mix(guess[vertices], shares)) + firmness * guess,
        spread(wanted) + firmness * start,
        start,
    )
    return replace(level, normals=_unit(normals).astype(np.float32))


class _NormalLookup:
    """Finds the normal of a surface at a place of its texture."""

    def __init__(self, surface):
        self._surface = surface
        self._limit = float(surface.size().max()) * MAX_DRIFT
        flat = np.column_stack([surface.uvs, np.zeros(len(surface.uvs))])
        self._tree = BVHTree.FromPolygons(flat.tolist(), surface.triangles.tolist())

    def at(self, uvs, positions):
        """The normals, and whether each place lies on the same part of the model."""
        found = [self._tree.find_nearest((u, v, 0))[2] for u, v in uvs.tolist()]
        vertices = self._surface.triangles[found]
        shares = _shares(self._surface.uvs[vertices].astype(float), uvs)
        drift = np.linalg.norm(_mix(self._surface.positions[vertices], shares) - positions, axis=1)
        return _unit(_mix(self._surface.normals[vertices], shares)), drift < self._limit


def _shares(corners, points):
    """How much each corner of a flat triangle counts at a point; the nearest inside if outside."""
    a, b, c = corners[:, 0], corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0]
    point = points - a
    area = b[:, 0] * c[:, 1] - b[:, 1] * c[:, 0]
    area = np.where(np.abs(area) < 1e-14, 1e-14, area)
    second = (point[:, 0] * c[:, 1] - point[:, 1] * c[:, 0]) / area
    third = (b[:, 0] * point[:, 1] - b[:, 1] * point[:, 0]) / area
    shares = np.column_stack([1 - second - third, second, third]).clip(0, 1)
    return shares / shares.sum(axis=1, keepdims=True)


def _solve(apply, wanted, guess):
    """Conjugate gradients: finds the values for which `apply` gives `wanted`. Each of the three
    directions is its own problem."""
    left = wanted - apply(guess)
    step, size = left, (left**2).sum(axis=0)
    for _ in range(30):
        applied = apply(step)
        length = size / np.maximum((step * applied).sum(axis=0), 1e-30)
        guess = guess + length * step
        left = left - length * applied
        size, before = (left**2).sum(axis=0), size
        step = left + step * size / np.maximum(before, 1e-30)
    return guess


def _mix(corners, shares):
    return (corners * shares[..., None]).sum(axis=1)


def _add_up(index, values, count):
    index = index.reshape(-1)
    return np.column_stack([np.bincount(index, values[..., axis].reshape(-1), count) for axis in range(3)])


def _unit(vectors):
    length = np.linalg.norm(vectors, axis=1, keepdims=True)
    return np.where(length > 1e-6, vectors / np.maximum(length, 1e-6), [0, 0, 1])


def to_mesh(surface, name, material=None):
    """A Blender mesh whose vertices are joined across texture seams."""
    points, index = surface.points()
    corners = surface.triangles.reshape(-1)
    mesh = new_mesh(name, points, index[corners].reshape(-1, 3))
    mesh.uv_layers.new(name="UVMap").data.foreach_set("uv", surface.uvs[corners].reshape(-1))
    mesh.normals_split_custom_set(surface.normals[corners].tolist())
    if material:
        mesh.materials.append(material)
    return mesh


def new_mesh(name, points, triangles):
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(points.tolist(), [], triangles.tolist())
    mesh.shade_smooth()
    return mesh
