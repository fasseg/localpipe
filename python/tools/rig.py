"""Gives a prepared character a skeleton: bones from the joints that the user placed, and for every
vertex the bones that it follows.

Usage: python -I rig.py REQUEST.json (see `crates/core/src/rig.rs` for the request and the result)
"""
import sys
from pathlib import Path

# `python -I` leaves this folder out of the search path. At the end, it cannot hide other modules.
sys.path.append(str(Path(__file__).resolve().parent))

import protocol  # before everything that loads Blender
from protocol import ToolError

import bpy  # noqa: F401, brings mathutils along
import numpy as np

import glb
import skeleton
import surface
import voxels
import weights


def rig(request):
    stages = ["Open the model", "Build the skeleton", "Attach the surface", "Save the character"]
    progress = protocol.Progress(stages)
    progress.next()
    model = glb.read(Path(request["model"]))
    detailed = model.levels[0]
    positions = detailed.values["POSITION"].astype(float)
    low, high = positions.min(axis=0), positions.max(axis=0)
    joints = skeleton.read_joints(request["joints"], low, high)

    progress.next()
    bones = skeleton.from_joints(joints, low[1])
    step = float((high - low).max()) / weights.RESOLUTION
    body = voxels.solid(positions, detailed.corners, step, zip(bones.heads[1:], bones.tails[1:]))
    _check_inside(joints, body, float(high[1] - low[1]))
    bones = skeleton.fitted(bones, body)

    progress.next()
    softness = min(max(float(request["softness"]), 0.0), 1.0)
    bound = _bound(weights.Binding(bones, body, softness), softness, model.levels)

    progress.next()
    places, turns = zip(*skeleton.local_places(bones))
    described = zip(skeleton.NAMES, skeleton.PARENTS, places, turns, skeleton.inverse_bind_matrices(bones))
    glb.write(Path(request["output"]) / "model.glb", model, request["name"], list(described), bound)
    return ["model.glb"]


def _check_inside(joints, body, height):
    """A joint in the air beside the model would give a bone that carries nothing."""
    cubes = body.centres(~body.added)
    for name, joint in zip(skeleton.JOINTS, joints):
        if np.linalg.norm(cubes - joint, axis=1).min() > skeleton.MAX_OUTSIDE * height:
            raise ToolError(skeleton.outside_message(name))


def _bound(binding, softness, levels):
    """The bones and weights for every vertex of every level. They are worked out for the most
    detailed level and carried over to the others, so that all levels move alike. Vertices at the
    same place, on both sides of a texture seam, get the same."""
    places, place, triangles = surface.joined(levels[0].values["POSITION"], levels[0].corners)
    places = places.astype(float)
    directions = surface.facing(levels[0].values["NORMAL"], place, len(places))
    facing = surface.calmed(directions, places, triangles)
    shares, thickness, loose = binding.at(places, directions, facing)
    shares = surface.smoothed(shares, thickness, softness, places, triangles)
    shares = surface.stiffened(shares, loose, places, triangles)
    bound = [tuple(values[place] for values in weights.strongest(shares))]
    for level in levels[1:]:
        simple, place, _ = surface.joined(level.values["POSITION"], level.corners)
        directions = surface.facing(level.values["NORMAL"], place, len(simple))
        carried = surface.carried(shares, places, triangles, simple.astype(float), directions)
        bound.append(tuple(values[place] for values in weights.strongest(carried)))
    return bound


if __name__ == "__main__":
    protocol.run(rig, "The skeleton could not be made. Move the joints a little and try again.")
