"""The inside of a model as small cubes, and distances that never leave it. So an arm that hangs
close to the body is still far away from it: the way leads through the shoulder."""
import numpy as np

# The 26 cubes around a cube.
_AROUND = np.array(
    [[x, y, z] for x in (-1, 0, 1) for y in (-1, 0, 1) for z in (-1, 0, 1) if (x, y, z) != (0, 0, 0)]
)
# The 8 cubes whose middles surround a point.
_CORNERS = np.array([[x, y, z] for x in (0, 1) for y in (0, 1) for z in (0, 1)])
# Empty cubes around the model, so that no cube at the edge of the grid has a neighbour missing.
_MARGIN = 2
# A closed model encloses at least this many cubes for every cube that its surface touches.
LEAST_INSIDE = 0.15


class Solid:
    """The cubes that the surface touches or encloses. Each has a number; `count` stands for no cube."""

    def __init__(self, low, step, filled, skin, added):
        self.low, self.step = low, step
        self.cells = np.argwhere(filled)
        self.count = len(self.cells)
        self._numbers = np.full(filled.shape, self.count, np.int32)
        self._numbers[filled] = np.arange(self.count)
        around = self.cells[:, None] + _AROUND
        self.neighbours = self._numbers[around[..., 0], around[..., 1], around[..., 2]]
        self.lengths = np.linalg.norm(_AROUND, axis=1) * step
        self.on_surface = skin[filled]
        # Cubes that are no part of the model, but of the lines through it.
        self.added = added[filled]

    def centres(self, numbers=slice(None)):
        return self.low + (self.cells[numbers] + 0.5) * self.step

    def at(self, points):
        """The number of the cube around each point."""
        cells = np.floor((points - self.low) / self.step).astype(int)
        return self._lookup(cells)

    def around(self, points):
        """The eight cubes with their middles around each point, and how much each of them counts
        there: more, the nearer it is."""
        place = (points - self.low) / self.step - 0.5
        first = np.floor(place).astype(int)
        part = place - first
        shares = np.where(_CORNERS[None] == 1, part[:, None], 1 - part[:, None]).prod(axis=2)
        return self._lookup(first[:, None] + _CORNERS), shares

    def _lookup(self, cells):
        inside = ((cells >= 0) & (cells < self._numbers.shape)).all(axis=-1)
        cells = cells.clip(0, np.array(self._numbers.shape) - 1)
        return np.where(inside, self._numbers[cells[..., 0], cells[..., 1], cells[..., 2]], self.count)


def solid(positions, triangles, step, lines=()):
    """Fills the surface. If it has holes, so that hardly anything is enclosed, every cube that
    cannot be seen from outside counts as inside instead. The cubes along `lines` (pairs of points)
    always belong to the solid."""
    # One cube sits right in the middle of the model, so that a model with two equal sides gets two
    # equal sides of cubes, and what lies in the middle belongs to neither.
    corner, opposite = positions.min(axis=0).astype(float), positions.max(axis=0).astype(float)
    shape = (np.ceil((opposite - corner) / step).astype(int) + 2 * _MARGIN + 1) | 1
    low = (corner + opposite) / 2 - shape * step / 2
    skin = np.zeros(shape, bool)
    _mark(skin, low, step, _on_triangles(positions, triangles, step / 3))
    model = ~_reached_from_outside(~skin)
    if (model & ~skin).sum() < LEAST_INSIDE * skin.sum():
        model |= ~_seen_from_outside(~skin)
    filled = model.copy()
    for start, end in lines:
        _mark(filled, low, step, on_line(start, end, step / 3))
    return Solid(low, step, filled, skin, filled & ~model)


def _mark(grid, low, step, points):
    """Marks the cubes around the points. Bones may stick out of the model, but the cubes at the
    edge of the grid stay empty: they have no neighbours on one side."""
    cells = np.floor((points - low) / step).astype(int)
    cells = cells[((cells >= 1) & (cells < np.array(grid.shape) - 1)).all(axis=1)]
    grid[cells[:, 0], cells[:, 1], cells[:, 2]] = True


def on_line(start, end, spacing):
    count = int(np.ceil(np.linalg.norm(end - start) / spacing)) + 1
    return start + (end - start) * np.linspace(0, 1, count)[:, None]


def _on_triangles(positions, triangles, spacing):
    """Points on every triangle that are at most `spacing` apart."""
    corners = positions[triangles].astype(float)
    edges = corners - np.roll(corners, 1, axis=1)
    parts = np.ceil(np.linalg.norm(edges, axis=2).max(axis=1) / spacing).astype(int).clip(1)
    points = []
    for count in np.unique(parts):
        first, second = np.meshgrid(np.arange(count + 1), np.arange(count + 1), indexing="ij")
        inside = first + second <= count
        shares = np.stack([first[inside], second[inside], count - first[inside] - second[inside]], -1) / count
        points.append(np.einsum("ps,tsc->tpc", shares, corners[parts == count]).reshape(-1, 3))
    return np.concatenate(points)


def _reached_from_outside(empty):
    """Marks the empty cubes that connect to the edge of the grid."""
    reached = np.zeros_like(empty)
    reached[0], reached[-1] = empty[0], empty[-1]
    reached[:, 0], reached[:, -1] = empty[:, 0], empty[:, -1]
    reached[:, :, 0], reached[:, :, -1] = empty[:, :, 0], empty[:, :, -1]
    count = 0
    while count != (count := int(reached.sum())):
        for axis in range(3):
            for backwards in (False, True):
                reached = _along(reached, empty, axis, backwards)
    return reached


def _along(reached, empty, axis, backwards):
    """Lets the reached cubes spread in one direction, each as far as the cubes stay empty."""
    if backwards:
        reached, empty = np.flip(reached, axis), np.flip(empty, axis)
    place = np.arange(empty.shape[axis]).reshape([-1 if other == axis else 1 for other in range(3)])
    last_wall = np.maximum.accumulate(np.where(empty, -1, place), axis=axis)
    last_reached = np.maximum.accumulate(np.where(reached, place, -1), axis=axis)
    result = empty & (last_reached > last_wall)
    return np.flip(result, axis) if backwards else result


def _seen_from_outside(empty):
    """Marks the empty cubes with a free line of sight to the edge of the grid along an axis."""
    seen = np.zeros_like(empty)
    for axis in range(3):
        seen |= np.logical_and.accumulate(empty, axis=axis)
        seen |= np.flip(np.logical_and.accumulate(np.flip(empty, axis), axis=axis), axis)
    return seen


def to_lines(points, starts, ends, directions=False):
    """The distance from every point to the nearest of the lines; with `directions` also the
    direction from there to the point."""
    along = ends - starts
    lengths = (along**2).sum(axis=1).clip(1e-18)
    offset = points[:, None] - starts
    share = ((offset * along).sum(axis=2) / lengths).clip(0, 1)
    away = offset - share[..., None] * along
    distances = np.linalg.norm(away, axis=2)
    if not directions:
        return distances.min(axis=1)
    best = distances.argmin(axis=1)
    rows = np.arange(len(points))
    return distances[rows, best], away[rows, best] / distances[rows, best, None].clip(1e-12)


def spread(body, starts, values, limits=None):
    """The shortest way through the solid from the nearest start to every cube.

    `starts` has a row for every layer and a column for every start: several questions that are
    answered at once. A way stops where it gets longer than the limit of a cube in its layer.
    Returns the lengths, infinite where no way leads, and which start (its column) each way began at.
    """
    layers, width = len(starts), body.count + 1
    far = np.full((layers, width), np.inf)
    origin = np.full((layers, width), -1, np.int32)
    far[:, body.count] = -np.inf  # nothing gets into the cube that stands for none
    layer = np.repeat(np.arange(layers), [len(row) for row in starts])
    front = _closer(far, origin, layer * width + np.concatenate(starts), np.concatenate(values),
                    np.concatenate([np.arange(len(row)) for row in starts]))
    far, origin = far.reshape(-1), origin.reshape(-1)
    limits = None if limits is None else np.column_stack([limits, np.zeros(layers)]).reshape(-1)
    while front.size:
        targets = (front - front % width)[:, None] + body.neighbours[front % width]
        lengths = far[front][:, None] + body.lengths
        better = lengths < far[targets]
        if limits is not None:
            better &= lengths <= limits[targets]
        front = _closer(far, origin, targets[better], lengths[better],
                        np.broadcast_to(origin[front][:, None], targets.shape)[better])
    return far.reshape(layers, width)[:, :-1], origin.reshape(layers, width)[:, :-1]


def _closer(far, origin, targets, lengths, origins):
    """Writes the shortest of the new ways to each target. Returns the targets that got closer."""
    far, origin = far.reshape(-1), origin.reshape(-1)
    order = np.argsort(lengths, kind="stable")
    targets, first = np.unique(targets[order], return_index=True)
    shorter = lengths[order][first] < far[targets]
    targets, first = targets[shorter], first[shorter]
    far[targets] = lengths[order][first]
    origin[targets] = origins[order][first]
    return targets
