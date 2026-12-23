"""Shares of bones along a surface: smoothing them, and carrying them over to a simpler surface."""
import numpy as np
from mathutils.bvhtree import BVHTree

# How often every vertex moves towards the average of its neighbours.
ROUNDS = 30
# How far the shares are smoothed, as a share of the distance to the nearest bone: far from all
# bones (a cape, a skirt) nothing should change quickly, close to them the joints stay crisp.
# From hard (armour, machines) to soft.
HARD, SOFT = 0.1, 0.6
# How often the directions of the surface are averaged with their neighbours to see how it faces at
# large, and how long the average of directions of length 1 has to be to count as one direction.
CALM, ONE_WAY = 10, 0.6
# A loose part counts as small up to this share of the size of the model.
SMALL = 0.25
# Another place on the detailed surface is better than the nearest one if it faces the same way and
# is at most this much further away (factor, plus a share of the model's size).
FURTHER, SLACK = 2.0, 0.005


def smoothed(shares, thickness, softness, positions, triangles):
    """Evens out the shares between neighbours. `triangles` must join the vertices at the same
    place, as `joined` does."""
    used, first, end, amount, usual = _neighbours(positions, triangles)
    reach = (HARD + (SOFT - HARD) * softness) * thickness[used]
    # Averaging n times with rate r reaches about sqrt(n * r) edges far.
    rate = np.clip((reach / usual.clip(1e-9)) ** 2 / ROUNDS, 0, 1)[:, None]
    shares = _averaged(shares, used, first, end, amount, rate, ROUNDS)
    return shares / shares.sum(axis=1, keepdims=True)


def calmed(directions, positions, triangles):
    """The way the surface faces at large, without its folds and small details. No direction at all
    where it faces every way, as around a finger."""
    used, first, end, amount, _ = _neighbours(positions, triangles)
    calm = _averaged(directions, used, first, end, amount, 1.0, CALM)
    lengths = np.linalg.norm(calm, axis=1, keepdims=True)
    return np.where(lengths > ONE_WAY, calm / lengths.clip(1e-9), 0)


def stiffened(shares, loose, positions, triangles):
    """Gives every small part that hangs on nothing to one bone alone, so that it keeps its shape:
    a bag, an earring, a floating crystal. `loose` marks the vertices without a connection."""
    used, first, end, _, _ = _neighbours(positions, triangles)
    part = np.arange(len(positions))
    while True:
        lowest = part.copy()
        lowest[used] = np.minimum(part[used], np.minimum.reduceat(part[end], first))
        lowest = lowest[lowest]
        if np.array_equal(lowest, part):
            break
        part = lowest
    small = SMALL * float(np.ptp(positions, axis=0).max())
    shares = shares.copy()
    for number in np.unique(part[loose]):
        own = part == number
        if loose[own].mean() > 0.5 and np.ptp(positions[own], axis=0).max() < small:
            bone = shares[own].sum(axis=0).argmax()
            shares[own] = np.eye(shares.shape[1])[bone]
    return shares


def _neighbours(positions, triangles):
    """For the vertices with neighbours: their numbers, where the list of the neighbours of each
    starts, that list, how many they are and how far away they are on average."""
    edges = np.concatenate([triangles[:, [0, 1]], triangles[:, [1, 2]], triangles[:, [2, 0]]])
    edges = np.unique(np.concatenate([edges, edges[:, ::-1]]), axis=0)
    edges = edges[edges[:, 0] != edges[:, 1]]
    start, end = edges[:, 0], edges[:, 1]
    used, first = np.unique(start, return_index=True)
    lengths = np.linalg.norm(positions[start] - positions[end], axis=1)
    amount = np.add.reduceat(np.ones(len(start)), first)
    return used, first, end, amount, np.add.reduceat(lengths, first) / amount


def _averaged(values, used, first, end, amount, rate, rounds):
    """Moves the value of every vertex towards the average of its neighbours, again and again."""
    values = values.copy()
    for _ in range(rounds):
        average = np.add.reduceat(values[end], first, axis=0) / amount[:, None]
        values[used] += rate * (average - values[used])
    return values


def joined(positions, triangles):
    """The distinct places of the vertices, the place of each vertex, and the triangles between
    places. Vertices on both sides of a texture seam share a place."""
    places, place = np.unique(positions, axis=0, return_inverse=True)
    place = place.reshape(-1)
    return places, place, place[triangles]


def facing(normals, place, count):
    """One direction for every place: the average of the normals of its vertices."""
    total = np.zeros((count, 3))
    np.add.at(total, place, normals.astype(float))
    lengths = np.linalg.norm(total, axis=1, keepdims=True)
    return np.where(lengths > 1e-6, total / np.maximum(lengths, 1e-6), 0)


def carried(shares, positions, triangles, places, directions):
    """The shares at `places` (which face `directions`) of a simpler surface, read from the
    detailed one at the nearest place that faces the same way."""
    tree = BVHTree.FromPolygons(positions.tolist(), triangles.tolist())
    corners = positions[triangles]
    across = np.cross(corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0])
    across /= np.linalg.norm(across, axis=1, keepdims=True).clip(1e-30)
    slack = float(np.ptp(positions, axis=0).max()) * SLACK
    found, spots = np.zeros(len(places), int), np.zeros((len(places), 3))
    for number, (place, direction) in enumerate(zip(places.tolist(), directions)):
        spot, _, triangle, distance = tree.find_nearest(place)
        if across[triangle] @ direction < 0:
            # The nearest place belongs to another layer, like the inside of a sleeve.
            others = tree.find_nearest_range(place, distance * FURTHER + slack)
            same = [(far, index, where) for where, _, index, far in others if across[index] @ direction > 0]
            if same:
                _, triangle, spot = min(same, key=lambda item: item[:2])
        found[number], spots[number] = triangle, spot
    weights = _shares_in_triangle(corners[found], spots)
    return np.einsum("pc,pcb->pb", weights, shares[triangles[found]])


def _shares_in_triangle(corners, points):
    """How much each corner of a triangle counts at a point on it."""
    first, second = corners[:, 1] - corners[:, 0], corners[:, 2] - corners[:, 0]
    offset = points - corners[:, 0]
    a, b, c = (first * first).sum(axis=1), (first * second).sum(axis=1), (second * second).sum(axis=1)
    d, e = (offset * first).sum(axis=1), (offset * second).sum(axis=1)
    size = (a * c - b * b).clip(1e-30)
    u, v = ((c * d - b * e) / size).clip(0, 1), ((a * e - b * d) / size).clip(0, 1)
    weights = np.column_stack([1 - u - v, u, v]).clip(0, 1)
    return weights / weights.sum(axis=1, keepdims=True)
