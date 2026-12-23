"""Writes a set of building pieces in the form that a game engine expects.

Usage: python -I export_pieces.py REQUEST.json, with `model` (the output `pieces` of a `PIECES` job, see
`crates/core/src/material.rs`), `name`, `profile`, `grid` and `output`.
"""
import math
import re
import sys
from pathlib import Path

# `python -I` leaves this folder out of the search path. At the end, it cannot hide other modules.
sys.path.append(str(Path(__file__).resolve().parent))

import protocol  # before everything that loads Blender
from protocol import ToolError

import bpy  # brings mathutils along
import numpy as np
from mathutils import Matrix

import blender
import building
import engines

# Characters cannot walk up steeper slopes unless somebody allows it: 45 degrees in Godot and Unity,
# 44.8 in Unreal.
WALKABLE = 44


def export(request):
    profile = {"godot": _godot, "unity": _unity, "unreal": _unreal, "blender": _blender}[request["profile"]]
    progress = protocol.Progress(["Open the pieces", "Write the files"])
    progress.next()
    # Joined across texture seams again, or the FBX would show the seams as cracks in the surface.
    meshes = blender.open_model(request["model"], merge_vertices=True)
    pieces = _pieces(meshes)
    if not pieces:
        raise ToolError("These are no building pieces. Make them again, then export them.")
    progress.next()
    folder = Path(request["output"])
    profile(folder, request["name"], pieces, request["grid"])
    return sorted(path.name for path in folder.iterdir())


def _pieces(meshes):
    """The model and the collision shapes of every piece, by its id. Each belongs to its piece as a
    child, in the order of their numbers."""
    kinds = "|".join(building.BUILDERS)
    found = {}
    for thing in meshes:
        if match := re.search(rf"_({kinds})_LOD0$", thing.name):
            # "half_wall" also ends like "wall".
            kind = "half_wall" if thing.name.endswith("_half_wall_LOD0") else match[1]
            found[kind] = (thing, sorted(thing.children, key=lambda shape: shape.name))
    return {kind: found[kind] for kind in building.BUILDERS if kind in found}


def _godot(folder, name, pieces, grid):
    """The suffix turns a mesh into a static body with a convex shape. As children of their piece,
    these end up in a MeshLibrary."""
    _name_pieces(name, pieces, "-convcolonly")
    blender.save_glb(folder / f"{name}.glb")
    # A post stands on its pivot either way.
    centred = any(_bounds(model)[0][0] < -grid / 8 for kind, (model, _) in pieces.items() if kind != "post")
    engines.write_readme(
        folder,
        f"Copy {name}.glb into your Godot project and drag it into a scene. Every piece is a node of its own.",
        _snap(pieces, grid),
        f"For a GridMap: right-click {name}.glb, New Inherited Scene, then Scene > Export As > MeshLibrary.",
        f"Give the GridMap cells of this size and switch off Center {'Y' if centred else 'X, Y and Z'}.",
        "A cell holds one piece, so use one GridMap for walls and another one for floors.",
        *_steepness(pieces, grid, "Floor > Max Angle"),
    )


def _blender(folder, name, pieces, grid):
    _name_pieces(name, pieces, "")
    blender.save_glb(folder / f"{name}.glb")
    engines.write_readme(
        folder,
        f"Open {name}.glb with File > Import > glTF 2.0. Every piece is an object of its own.",
        _snap(pieces, grid),
        "The meshes with COL in their name are simple shapes for physics. Hide them with the eye symbol.",
    )


def _name_pieces(name, pieces, suffix):
    for kind, (model, shapes) in pieces.items():
        engines.rename(model, f"{name}_{kind}")
        for number, shape in enumerate(shapes):
            engines.rename(shape, f"{name}_{kind}_COL_{number:02}{suffix}")


def _unity(folder, name, pieces, grid):
    materials = _use_materials(folder, name, pieces, engines.unity_pictures, "")
    _to_the_origin(pieces)
    for kind, (model, shapes) in pieces.items():
        engines.unity_model(folder, f"{name}_{kind}", [model], shapes)
    engines.write_readme(
        folder,
        "Copy this folder into Assets. Some things need to be done by hand:",
        "Materials: click a MaskMap and switch off sRGB. Select all models without collision in their name,",
        f"and choose Materials > Extract Materials. In {' and '.join(materials)}, put the MaskMap into the slots",
        "Metallic Map and Occlusion Map and set Smoothness to 1.",
        "Collision: drag the file with collision in its name onto its piece in the scene. Select all parts below it,",
        "remove their Mesh Renderer, add a Mesh Collider and tick Convex.",
        _snap(pieces, grid),
        *_steepness(pieces, grid, "Slope Limit"),
    )


def _unreal(folder, name, pieces, grid):
    # Before everything is turned into centimetres.
    snap = _snap(pieces, grid, 100, "cm")
    steep = _steepness(pieces, grid, "Walkable Floor Angle")
    materials = _use_materials(folder, name, pieces, engines.unreal_pictures, "M_")
    _to_the_origin(pieces)
    for kind, (model, shapes) in pieces.items():
        engines.unreal_model(folder, f"{name}_{kind}", [model], shapes)
    engines.write_readme(
        folder,
        "Drag all files into the Content Browser. Leave Import Collision switched on.",
        "Open the pictures with ORM in their name: switch off sRGB and choose Masks as compression.",
        f"Add them to {' and '.join(materials)}: connect red to Ambient Occlusion, green to Roughness",
        "and blue to Metallic.",
        snap,
        *steep,
    )


def _use_materials(folder, name, pieces, write_pictures, prefix):
    """Writes the pictures of every material once. Returns the names of the materials."""
    made = {}
    for model, _ in pieces.values():
        old = model.data.materials[0]
        if old not in made:
            # The materials of these files end in what they are for.
            role = old.name.rsplit("_", 1)[-1]
            pictures = write_pictures(folder, f"{name}_{role}", blender.textures(old))
            made[old] = engines.fbx_material(f"{prefix}{name}_{role}", *pictures)
        model.data.materials[0] = made[old]
    return [material.name for material in made.values()]


def _to_the_origin(pieces):
    """In a file of its own, a piece has its pivot in the middle of the world."""
    for model, shapes in pieces.values():
        for thing in (model, *shapes):
            thing.parent = None
            thing.matrix_world = Matrix()


def _snap(pieces, grid, scale=1, unit="m"):
    """How to put the pieces together."""
    height = _height(pieces)
    upwards = f", {height * scale:g} {unit} up" if height else ""
    return f"Move the pieces in steps of {grid * scale:g} {unit} to the sides{upwards}, and turn them by 90 degrees."


def _steepness(pieces, grid, setting):
    ways_up = [kind for kind in ("stairs", "ramp") if kind in pieces]
    degrees = max((building.angle(kind, grid, _height(pieces)) for kind in ways_up), default=0)
    if degrees <= WALKABLE:
        return []
    return [f"The way up rises by {math.ceil(degrees)} degrees. Allow this for your characters: {setting}."]


def _height(pieces):
    """The height of a storey. Floors alone do not know it."""
    tops = [_bounds(model)[1][2] for kind, (model, _) in pieces.items() if kind != "floor"]
    return round(max(tops, default=0), 4)


def _bounds(model):
    points = np.array([vertex.co for vertex in model.data.vertices])
    return points.min(axis=0), points.max(axis=0)


if __name__ == "__main__":
    protocol.run(export, "The building pieces could not be exported. Make them again and repeat the export.")
