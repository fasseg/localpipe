"""Simple convex shapes that physics engines use in place of the model."""
import bmesh
import coacd
import numpy as np

import geometry

# PhysX (Unity, Unreal) allows 255 vertices and faces per shape; fewer are faster.
MAX_VERTICES = 48
# A shape follows the model closely enough when nothing sticks out more than this share of its size.
HULL_ERROR = 0.002
# Physics engines reject flat shapes, so none is thinner than this share of its size.
MIN_THICKNESS = 0.005
# Splitting takes seconds instead of a minute with this many triangles.
SPLIT_TRIANGLES = 3000


def box(points):
    """The smallest upright box around the points."""
    low, high = points.min(axis=0).astype(float), points.max(axis=0).astype(float)
    centre = (low + high) / 2
    half = np.maximum(high - low, (high - low).max() * MIN_THICKNESS) / 2
    corners = [[x, y, z] for x in (-1, 1) for y in (-1, 1) for z in (-1, 1)]
    return convex(centre + half * corners)


def hull(points):
    """One convex shape around the points, with at most `MAX_VERTICES` vertices."""
    size = float(np.ptp(points, axis=0).max())
    points, axes = _thickened(points.astype(float), size)
    points, triangles = convex(points)
    if len(points) <= MAX_VERTICES:
        return points, triangles

    # Start with the outermost points and add the one that sticks out most, again and again.
    along = points @ axes.T
    chosen = list(dict.fromkeys([*along.argmin(axis=0), *along.argmax(axis=0)]))
    while True:
        shape = convex(points[chosen])
        outside = distances(points, *shape).max(axis=1)
        if len(chosen) >= MAX_VERTICES or outside.max() < size * HULL_ERROR:
            return shape
        chosen.append(int(outside.argmax()))


def _thickened(points, size):
    """Gives flat points a thickness. Also returns the directions to look for outermost points."""
    main_axes = np.linalg.svd(points - points.mean(axis=0), full_matrices=False)[2]
    for axis in main_axes:
        if np.ptp(points @ axis) < size * MIN_THICKNESS:
            shift = axis * size * MIN_THICKNESS / 2
            points = np.concatenate([points - shift, points + shift])
    return points, np.concatenate([np.eye(3), main_axes])


def pieces(surface, limit):
    """At most `limit` convex shapes that follow the form of the model."""
    if surface.count > SPLIT_TRIANGLES:
        surface = geometry.collapse(surface, SPLIT_TRIANGLES)
    points, index = surface.points()
    triangles = index[surface.triangles]
    coacd.set_log_level("error")
    parts = coacd.run_coacd(
        coacd.Mesh(points.astype(float), triangles.astype(np.int32)),
        max_convex_hull=limit,
        # Rebuilds the surface, which only an open one needs.
        preprocess_mode="off" if geometry.is_closed(triangles) else "on",
        mcts_iterations=60,
        seed=1,
    )
    return [hull(part) for part, _ in parts] or [hull(points)]


def convex(points):
    """The exact convex hull, as points and triangles that face outwards."""
    shape = bmesh.new()
    for point in points:
        shape.verts.new(point)
    made = bmesh.ops.convex_hull(shape, input=shape.verts)
    unused = {item for item in made["geom_interior"] + made["geom_unused"] if isinstance(item, bmesh.types.BMVert)}
    bmesh.ops.delete(shape, geom=list(unused), context="VERTS")
    bmesh.ops.triangulate(shape, faces=shape.faces)
    bmesh.ops.recalc_face_normals(shape, faces=shape.faces)
    shape.verts.index_update()
    points = np.array([vertex.co for vertex in shape.verts], float).reshape(-1, 3)
    triangles = np.array([[vertex.index for vertex in face.verts] for face in shape.faces], int).reshape(-1, 3)
    shape.free()
    return points, triangles


def distances(points, corners, triangles):
    """How far each point lies outside of each face of a convex shape; negative is inside."""
    a, b, c = (corners[triangles[:, corner]] for corner in range(3))
    normals = np.cross(b - a, c - a)
    normals /= np.maximum(np.linalg.norm(normals, axis=1, keepdims=True), 1e-30)
    return points @ normals.T - (normals * a).sum(axis=1)
