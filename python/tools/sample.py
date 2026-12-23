"""A small building that shows the pieces in use: two storeys in a corner, open towards the viewer,
who looks from the front right.

    back, z = 0         Above the left column there is a second storey. The stairs lead up to it
    +-------+-------+-------+    from the right, the ramp from the front. Places are in grid steps
    | room  | stairs|       |    along X and Z and in storeys along Y.
    +-------+-------+-------+
    | room  )       |       |    The archway leads into the lower room.
    +-------+-------+-------+
    | ramp  |
    +-------+
"""
WALLS = ("wall", "window", "doorway", "archway", "half_wall")


def sample(chosen):
    """Kind, place of the pivot and quarter turns of every piece, only with those that were chosen."""
    placed = []

    def put(kind, x, storey, z, turns=0):
        if kind in chosen:
            placed.append((kind, (x, storey, z), turns))

    def wall(kind, x, storey, z, turns=0):
        """The wanted kind of wall, or the next best."""
        put(next((other for other in (kind, *WALLS) if other in chosen), kind), x, storey, z, turns)

    rows = 3 if "ramp" in chosen else 2
    for x, z in [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1), (0, 2)][: 3 * 2 + rows - 2]:
        put("floor", x, 0, z)
    put("floor", 0, 1, 0)
    put("floor", 0, 1, 1)
    put("stairs", 1, 0, 1, 1)  # up to the left
    put("ramp", 0, 0, 2)

    # Along the back, looking to the front.
    wall("window", 0, 0, 0)
    wall("wall", 1, 0, 0)
    wall("doorway", 2, 0, 0)
    wall("window", 0, 1, 0)
    wall("wall", 1, 1, 0)
    put("half_wall", 2, 1, 0)
    # Along the left side, looking to the right. Turned like this, a wall runs to the back.
    wall("wall", 0, 0, 1, 1)
    wall("window", 0, 0, 2, 1)
    wall("wall", 0, 1, 1, 1)
    wall("window", 0, 1, 2, 1)
    wall("archway", 1, 0, 2, 1)  # below the edge of the upper floor

    for x, z in ((0, 0), (0, 2), (3, 0), (1, 1), (1, 2)):
        put("post", x, 0, z)
    for x, z in ((0, 0), (0, 2)):
        put("post", x, 1, z)
    return placed
