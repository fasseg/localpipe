"""Builds walls, floors and so on that fit together, and a small building made of them.

Usage: python -I make_pieces.py REQUEST.json (see `PIECES` in `crates/core/src/material.rs`)
"""
import math
import sys
from pathlib import Path

# `python -I` leaves this folder out of the search path. At the end, it cannot hide other modules.
sys.path.append(str(Path(__file__).resolve().parent))

import protocol  # before everything that loads Blender
from protocol import ToolError

import bpy
from mathutils import Matrix

import blender
import building
import geometry
from sample import sample


def make(request):
    chosen = [kind for kind in building.BUILDERS if kind in request["pieces"]]
    if not chosen or len(chosen) != len(set(request["pieces"])):
        raise ToolError("Choose at least one building piece.", f"pieces: {request['pieces']}")
    grid = building.Grid(request["grid"], request["height"], request["thickness"])
    progress = protocol.Progress(["Build the pieces", "Put up the sample building", "Save the pieces"])

    progress.next()
    bpy.ops.wm.read_factory_settings(use_empty=True)
    materials = _Materials(request)
    pieces = {}
    for kind in chosen:
        piece = building.build(kind, grid, materials.repeats(kind, grid))
        pivot = building.to_blender(piece.centre if request["pivot"] == "center" else [0, 0, 0])
        pieces[kind] = _Meshes(f"{request['name']}_{kind}", piece, pivot, materials.of(kind))

    progress.next()
    folder = Path(request["output"])
    for kind, place, turns in sample(chosen):
        position = [place[0] * grid.step, place[1] * grid.height, place[2] * grid.step]
        _put(pieces[kind], position, turns)
    blender.save_glb(folder / "sample.glb")

    progress.next()
    for thing in list(bpy.data.objects):
        bpy.data.objects.remove(thing)
    for kind, position in _side_by_side(chosen, grid):
        _put(pieces[kind], position)
    blender.save_glb(folder / "pieces.glb")
    return ["sample.glb", "pieces.glb"]


class _Materials:
    """Walls and floors have a material each, or share one."""

    def __init__(self, request):
        self._request = request
        self._made = {}
        same = request["floor_base_color"] in (None, request["wall_base_color"])
        self._floor = "wall" if same else "floor"

    def _role(self, kind):
        return self._floor if kind in building.OF_FLOOR else "wall"

    def repeats(self, kind, grid):
        """How often the texture repeats within a grid step. Only a whole number fits to the next piece."""
        size = self._request[f"{self._role(kind)}_size"]
        if not math.isfinite(size) or size <= 0:
            raise ToolError("The size of a material must be more than 0 metres.", f"size: {size}")
        return max(1, math.floor(grid.step / size + 0.5))

    def of(self, kind):
        role = self._role(kind)
        if role not in self._made:
            pictures = (self._request[f"{role}_{name}"] for name in ("base_color", "normal", "orm"))
            self._made[role] = blender.make_material(f"{self._request['name']}_{role}", *pictures)
        return self._made[role]


class _Meshes:
    def __init__(self, name, piece, pivot, material):
        self.pivot = Matrix.Translation(pivot)
        self.model = geometry.to_mesh(piece.surface, f"{name}_LOD0", material)
        self.shapes = [
            geometry.new_mesh(f"{name}_COL_{number:02}", points, triangles)
            for number, (points, triangles) in enumerate(piece.shapes)
        ]
        for mesh in (self.model, *self.shapes):
            mesh.transform(Matrix.Translation(-pivot))


def _put(piece, position, turns=0):
    """Places a piece as if its pivot was the corner. `position` has Y up; the turns are quarters,
    counter-clockwise from above."""
    turn = Matrix.Rotation(math.radians(90 * turns), 4, "Z")
    place = Matrix.Translation(building.to_blender(position)) @ turn
    thing = bpy.data.objects.new(piece.model.name, piece.model)
    thing.matrix_world = place @ piece.pivot
    bpy.context.scene.collection.objects.link(thing)
    for shape in piece.shapes:
        part = bpy.data.objects.new(shape.name, shape)
        part.parent = thing
        bpy.context.scene.collection.objects.link(part)


def _side_by_side(chosen, grid):
    """Walls in front, and everything that is made of the floors' material far enough behind them to
    be seen."""
    gap = max(grid.step * 0.3, grid.post * 2)
    for depth, row in (
        (0, [kind for kind in chosen if kind not in building.OF_FLOOR]),
        (-grid.step - grid.height, [kind for kind in chosen if kind in building.OF_FLOOR]),
    ):
        place = 0.0
        for kind in row:
            yield kind, (place, 0, depth)
            place += {"half_wall": grid.step / 2, "post": 0}.get(kind, grid.step) + gap


if __name__ == "__main__":
    protocol.run(make, "The building pieces could not be made. Try again with other settings.")
