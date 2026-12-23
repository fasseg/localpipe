"""Turns a generated 3D model into a game asset: size, pivot, levels of detail and collision shapes.

Usage: python -I prepare.py REQUEST.json (see `crates/core/src/asset.rs` for the request)
"""
import math
import sys
from dataclasses import replace
from pathlib import Path

# `python -I` leaves this folder out of the search path. At the end, it cannot hide other modules.
sys.path.append(str(Path(__file__).resolve().parent))

import protocol  # before everything that loads Blender
from protocol import ToolError

import bpy
import numpy as np

import blender
import collision
import geometry
import tangents

MIN_TRIANGLES = 48
MAX_LEVELS = 4
MAX_PIECES = 64
MIN_SIZE, MAX_SIZE = 0.001, 10_000.0  # metres


def prepare(request):
    with_collision = request["collision"] != "none"
    progress = protocol.Progress(
        ["Open the model", "Clean up", "Make levels of detail"]
        + ["Make collision shapes"] * with_collision
        + ["Save the asset"]
    )

    progress.next()
    objects = blender.open_model(request["model"])
    material = _only_material(objects)

    progress.next()
    surface = geometry.clean(geometry.from_objects(objects))
    if not surface.count:
        raise ToolError("The 3D model is empty. Create it again and repeat this step.")
    surface = geometry.turned(geometry.tilted(surface, request["tilt"]), request["turn"])

    progress.next()
    levels = _levels(surface, request["triangles"], request["levels"])

    shapes = []
    if with_collision:
        progress.next()
        shapes = _shapes(surface, levels[0], request["collision"], request["pieces"])

    progress.next()
    scale = _scale(levels[0].size(), request["size"], request["size_axis"])
    scale = scale * _stretch(levels[0].size() * scale, request["grid"])
    offset = _offset(levels[0].positions * scale, request["pivot"])
    for thing in list(bpy.data.objects):
        bpy.data.objects.remove(thing)
    name = request["name"]
    if blender.NORMAL in blender.textures(material) and tangents.green_points_down(request["model"]):
        blender.flip_green(material)
    _finish_material(material, name, geometry.is_closed(surface.points()[1][surface.triangles]))
    for number, level in enumerate(levels):
        _show(geometry.to_mesh(_placed(level, scale, offset), f"{name}_LOD{number}", material))
    for number, (points, triangles) in enumerate(shapes):
        _show(geometry.new_mesh(f"{name}_COL_{number:02}", points * scale + offset, triangles))
    blender.save_glb(Path(request["output"]) / "model.glb")
    return ["model.glb"]


def _only_material(objects):
    materials = {slot.material for thing in objects for slot in thing.material_slots if slot.material}
    if len(materials) != 1 or not all(thing.data.uv_layers for thing in objects):
        raise ToolError(
            "This 3D model has no texture that fits. Only models that were made here can be prepared.",
            f"{len(materials)} materials, texture coordinates: {[len(o.data.uv_layers) for o in objects]}",
        )
    return materials.pop()


def _levels(surface, limit, wanted):
    """Every level is made from the full surface, which keeps errors from adding up."""
    levels = [geometry.simplify_by_force(surface, max(limit, MIN_TRIANGLES))]
    while len(levels) < min(wanted, MAX_LEVELS):
        target = max(levels[-1].count // 2, MIN_TRIANGLES)
        level = geometry.simplify(surface, target)
        if level.count > target or level.count == levels[-1].count:
            break  # fewer triangles would ruin the model, so it gets fewer levels
        levels.append(level)
    return [level if level is surface else geometry.match_normals(level, surface) for level in levels]


def _shapes(surface, detailed, kind, limit):
    if kind == "box":
        return [collision.box(detailed.positions)]
    if kind == "hull":
        return [collision.hull(detailed.points()[0])]
    return collision.pieces(surface, min(max(limit, 1), MAX_PIECES))


def _scale(size, wanted, axis):
    longest = float(size.max())
    current = float(size[2]) if axis == "height" else longest
    if current < longest * 1e-4:
        raise ToolError("The model is flat, so it has no height. Set the size of its longest side instead.")
    if not math.isfinite(wanted) or wanted <= 0:
        raise ToolError("The size must be more than 0 metres.", f"size: {wanted}")
    return min(max(wanted, MIN_SIZE), MAX_SIZE) / current


def _stretch(size, grid):
    """Factors that make every side a whole number of grid steps long. Sides that would have to change
    by more than a quarter keep their length."""
    if not math.isfinite(grid) or grid < 0:
        raise ToolError("The grid must be more than 0 metres.", f"grid: {grid}")
    if grid == 0:
        return np.ones(3)
    wanted = np.maximum(np.round(size / grid), 1) * grid
    fits = np.abs(wanted - size) <= size / 4
    return np.where(fits, wanted / np.maximum(size, 1e-30), 1)


def _offset(positions, pivot):
    """The shift that brings the pivot to the origin."""
    if pivot == "keep":
        return np.zeros(3)
    low, high = positions.min(axis=0), positions.max(axis=0)
    if pivot == "corner":  # to the left at the back; in Blender, the back is where Y is high
        return -np.array([low[0], high[1], low[2]])
    centre = (low + high) / 2
    return -np.array([centre[0], centre[1], low[2] if pivot == "bottom" else centre[2]])


def _placed(level, scale, offset):
    """Puts size and pivot into the vertices, so that the object itself has no transform."""
    # Where a surface is stretched, its normals lean the other way.
    normals = level.normals / scale
    normals /= np.maximum(np.linalg.norm(normals, axis=1, keepdims=True), 1e-30)
    positions = level.positions * scale + offset
    return replace(level, positions=positions.astype(np.float32), normals=normals.astype(np.float32))


def _show(mesh):
    bpy.context.scene.collection.objects.link(bpy.data.objects.new(mesh.name, mesh))


def _finish_material(material, name, closed):
    material.name = name
    # Back faces cost time and are never visible in a closed model. Where a thin wall was simplified,
    # they would even show through.
    material.use_backface_culling = closed
    pictures = blender.textures(material)
    for role, suffix in ((blender.BASE_COLOUR, "color"), (blender.ORM, "orm"), (blender.NORMAL, "normal")):
        if role in pictures:
            pictures[role].name = f"{name}_{suffix}"


if __name__ == "__main__":
    protocol.run(prepare, "The model could not be made ready for games. Try again with other settings.")
