"""Writes a character with a skeleton in the form that a game engine expects.

Usage: python -I export_character.py REQUEST.json (see `crates/core/src/rig.rs` for the skeleton)
"""
import re
import sys
import textwrap
from pathlib import Path

# `python -I` leaves this folder out of the search path. At the end, it cannot hide other modules.
sys.path.append(str(Path(__file__).resolve().parent))

import protocol  # before everything that loads Blender
from protocol import ToolError

import bpy

import blender
import engines
import movements
import skeleton as bones


def export(request):
    profile = {"godot": _godot, "unity": _unity, "unreal": _unreal, "blender": _blender}[request["profile"]]
    progress = protocol.Progress(["Open the character", "Write the files"])
    progress.next()
    chosen = movements.read(request.get("movements"))
    # Joined across texture seams again, or the FBX would show the seams as cracks in the surface.
    meshes = blender.open_model(request["model"], merge_vertices=True)
    levels = _levels(meshes)
    skeleton = next((thing for thing in bpy.data.objects if thing.type == "ARMATURE"), None)
    if not levels or not skeleton:
        raise ToolError("This character has no skeleton yet. Give it one first, then export it.")
    progress.next()
    folder = Path(request["output"])
    profile(folder, request["name"], levels, skeleton, chosen)
    return sorted(path.name for path in folder.iterdir())


def _levels(meshes):
    """The meshes of the character, the most detailed one first."""
    found = [(int(match[1]), thing) for thing in meshes if (match := re.search(r"_LOD(\d+)$", thing.name))]
    return [thing for _, thing in sorted(found, key=lambda item: item[0])]


def _godot(folder, name, levels, skeleton, chosen):
    """Only the most detailed level: Godot makes the others by itself on import, for characters too,
    and would draw ours on top of each other."""
    for level in levels[1:]:
        bpy.data.objects.remove(level)
    engines.rename(levels[0], name)
    height, middle = _capsule(levels[0])
    engines.save_character_glb(folder / f"{name}.glb")
    if chosen:
        movements.add_to_glb(folder / f"{name}.glb", chosen, {bone: bone for bone in bones.NAMES})
    engines.write_godot_settings(folder / f"{name}.glb.import", skeleton, chosen)
    engines.write_readme(
        folder,
        f"Copy {name}.glb and {name}.glb.import into your project together. The second file prepares the skeleton",
        "for animations: the arms are stretched out until one plays.",
        "To use a file with animations: double-click it, choose its Skeleton3D, and under Retarget create",
        "a new BoneMap with a new SkeletonProfileHumanoid as its profile. Then import it again.",
        *_about(
            chosen, "Movements: the AnimationPlayer of the character has",
            "In a script of the character, $AnimationPlayer.play(\"...\") with one of these names shows it.",
            "These repeat by themselves:",
        ),
        "Collision: put the character below a CharacterBody3D, add a CollisionShape3D there",
        f"with a CapsuleShape3D. Set its height to {height:.2f} and its position to {middle:.2f} above the ground.",
    )


def _blender(folder, name, levels, skeleton, chosen):
    names = engines.blender_skeleton(skeleton, levels[0])
    for number, level in enumerate(levels):
        engines.rename(level, f"{name}_LOD{number}")
    engines.save_character_glb(folder / f"{name}.glb")
    if chosen:
        movements.add_to_glb(folder / f"{name}.glb", chosen, names)
    engines.write_readme(
        folder,
        f"Open {name}.glb with File > Import > glTF 2.0.",
        *[
            f"All versions of the character sit in the same place: {name}_LOD0 is the most detailed one.",
            "Hide the others with the eye symbol in the list at the top right.",
        ]
        * (len(levels) > 1),
        "To pose the character, click its skeleton and choose Pose Mode at the top left.",
        "Pose > Copy Pose and Pose > Paste Pose Flipped put a pose on the other side.",
        *_about(
            chosen, "Movements: the skeleton has the actions",
            "They have 30 frames per second. Choose that under Output > Frame Rate before you import the file.",
            "To choose one, click the skeleton, open the Dope Sheet, switch it from Dope Sheet to Action Editor, and",
            "take the action from the list in the middle of its header. The NLA editor has each on a track of its",
            "own, switched off. These can be repeated without a jump:",
        ),
    )


def _unity(folder, name, levels, skeleton, chosen):
    height, middle = _capsule(levels[0])
    _use_material(levels, name, engines.unity_pictures(folder, name, blender.textures(levels[0].data.materials[0])))
    engines.unity_character(folder, name, levels, skeleton, chosen)
    engines.write_readme(
        folder,
        "Copy this folder into Assets. Some things need to be done by hand:",
        f"Animations: click {name}, choose Rig, set Animation Type to Humanoid and click Apply. If the arms look",
        "wrong later, click Configure there and choose Pose > Enforce T-Pose.",
        *_about(
            chosen, "Movements: after that, the tab Animation has the clips",
            "For each clip, tick Bake Into Pose for Root Transform Rotation, Position (Y) and Position (XZ) and choose",
            "Original below them. Otherwise the whole object moves instead of the body, or a sitting body stays up.",
            "Click Apply at the end. Tick Loop Time as well for:",
        ),
        f"Material: click {name}_MaskMap and switch off sRGB. Click {name}, choose Materials > Extract Materials,",
        "and put the MaskMap into the slots Metallic Map and Occlusion Map. Set Smoothness to 1.",
        "Collision: add a Character Controller, or a Capsule Collider, to the character in your scene.",
        f"Set its Height to {height:.2f} and the Y of its Center to {middle:.2f}.",
    )


def _unreal(folder, name, levels, skeleton, chosen):
    pictures = blender.textures(levels[0].data.materials[0])
    height, middle = _capsule(levels[0])
    _use_material(levels, f"M_{name}", engines.unreal_pictures(folder, name, pictures))
    engines.unreal_character(folder, name, levels, skeleton, chosen)
    engines.write_readme(
        folder,
        f"Drag SK_{name}.fbx into the Content Browser and import it as a skeletal mesh with a new skeleton.",
        "Animations: right-click an animation of the Unreal mannequin, choose Retarget Animation Assets,",
        "and select this character as the target. Unreal then makes the IK Retargeter by itself.",
        *_about(
            chosen, "Movements: every file that begins with A_ is one of",
            f"Import them after the character, and choose the skeleton of SK_{name} in the dialog.",
            "These can be repeated without a jump, with Loop Animation in an Animation Blueprint:",
            spelled=engines.unreal_name,
        ),
        f"Material: drag T_{name}_ORM.png there too and open it: switch off sRGB and choose Masks as compression.",
        f"In the material M_{name}, add this picture and connect its red output to Ambient Occlusion,",
        "green to Roughness and blue to Metallic.",
        f"Collision: a Character blueprint has a capsule. Set its Capsule Half Height to {height * 50:.0f}. Choose this",
        f"character for its Mesh, with {round(-middle * 100)} as Z of the location and -90 as Z of the rotation.",
    )


def _about(chosen, beginning, *lines, spelled=str):
    """The part of a README about the movements: what there is, what to do, and which of them are loops.
    The last line announces the loops. `spelled` gives the name of a movement in this engine."""
    if not chosen:
        return []
    names = [spelled(movement.id) for movement in chosen]
    loops = [spelled(movement.id) for movement in chosen if movement.loops]
    return [
        *textwrap.wrap(f"{beginning} {', '.join(names)}.", 110),
        "All of them stay in place: your game moves the character, and lifts it in a jump.",
        *lines[:-1],
        *(textwrap.wrap(f"{lines[-1]} {', '.join(loops)}.", 110) if loops else []),
    ]


def _use_material(levels, name, pictures):
    material = engines.fbx_material(name, *pictures)
    for level in levels:
        level.data.materials[0] = material


def _capsule(level):
    """The height of a capsule around the character and of its middle, in metres."""
    heights = [vertex.co.z for vertex in level.data.vertices]
    return max(heights) - min(heights), (max(heights) + min(heights)) / 2


if __name__ == "__main__":
    protocol.run(export, "The character could not be exported. Give it a skeleton again and repeat the export.")
