"""Writes a prepared model in the form that a game engine expects.

Usage: python -I export.py REQUEST.json (see `crates/core/src/asset.rs` for the prepared file)
"""
import re
import sys
from pathlib import Path

# `python -I` leaves this folder out of the search path. At the end, it cannot hide other modules.
sys.path.append(str(Path(__file__).resolve().parent))

import protocol  # before everything that loads Blender
from protocol import ToolError

import bpy

import blender
import engines


def export(request):
    profile = {"godot": _godot, "unity": _unity, "unreal": _unreal, "blender": _blender}[request["profile"]]
    progress = protocol.Progress(["Open the model", "Write the files"])
    progress.next()
    # Joined across texture seams again, or the FBX would show the seams as cracks in the surface.
    meshes = blender.open_model(request["model"], merge_vertices=True)
    levels = _numbered(meshes, r"_LOD(\d+)$")
    shapes = _numbered(meshes, r"_COL_(\d+)$")
    if not levels:
        raise ToolError("This model is not ready for games yet. Make it ready first, then export it.")
    progress.next()
    folder = Path(request["output"])
    profile(folder, request["name"], levels, shapes)
    return sorted(path.name for path in folder.iterdir())


def _numbered(meshes, pattern):
    """The meshes whose names match, in the order of their numbers."""
    found = [(int(match[1]), thing) for thing in meshes if (match := re.search(pattern, thing.name))]
    return [thing for _, thing in sorted(found, key=lambda item: item[0])]


def _godot(folder, name, levels, shapes):
    """Only the most detailed level: Godot makes better ones by itself on import, and would draw
    ours on top of each other. The suffix turns a mesh into a static body with a convex shape."""
    _remove(levels[1:])
    engines.rename(levels[0], name)
    for number, shape in enumerate(shapes):
        engines.rename(shape, f"{name}_COL_{number:02}-convcolonly")
    blender.save_glb(folder / f"{name}.glb")


def _blender(folder, name, levels, shapes):
    for number, level in enumerate(levels):
        engines.rename(level, f"{name}_LOD{number}")
    for number, shape in enumerate(shapes):
        engines.rename(shape, f"{name}_COL_{number:02}")
    blender.save_glb(folder / f"{name}.glb")
    if len(levels) + len(shapes) > 1:
        engines.write_readme(
            folder,
            f"Open {name}.glb with File > Import > glTF 2.0.",
            f"All versions of the model sit in the same place: {name}_LOD0 is the most detailed one.",
            "Hide the others with the eye symbol in the list at the top right.",
            *["The meshes with COL in their name are simple shapes for physics."] * bool(shapes),
        )


def _remove(things):
    for thing in things:
        bpy.data.objects.remove(thing)


def _unity(folder, name, levels, shapes):
    _use_material(levels, name, engines.unity_pictures(folder, name, blender.textures(levels[0].data.materials[0])))
    engines.unity_model(folder, name, levels, shapes)
    engines.write_readme(
        folder,
        "Copy this folder into Assets. Some things need to be done by hand:",
        f"Material: click {name}_MaskMap and switch off sRGB. Click {name}, choose Materials > Extract Materials,",
        "and put the MaskMap into the slots Metallic Map and Occlusion Map. Set Smoothness to 1.",
        *[
            f"Collision: drag {name}_collision onto the model in your scene. Select all parts below it,",
            "remove their Mesh Renderer, add a Mesh Collider and tick Convex.",
        ]
        * bool(shapes),
    )


def _unreal(folder, name, levels, shapes):
    pictures = blender.textures(levels[0].data.materials[0])
    _use_material(levels, f"M_{name}", engines.unreal_pictures(folder, name, pictures))
    engines.unreal_model(folder, name, levels, shapes)
    engines.write_readme(
        folder,
        f"Drag SM_{name}.fbx into the Content Browser. Leave Import LODs and Import Collision switched on.",
        f"Then drag T_{name}_ORM.png there too and open it: switch off sRGB and choose Masks as compression.",
        f"In the material M_{name}, add this picture and connect its red output to Ambient Occlusion,",
        "green to Roughness and blue to Metallic.",
    )


def _use_material(levels, name, pictures):
    material = engines.fbx_material(name, *pictures)
    for level in levels:
        level.data.materials[0] = material


if __name__ == "__main__":
    protocol.run(export, "The model could not be exported. Make it ready for games again and repeat the export.")
