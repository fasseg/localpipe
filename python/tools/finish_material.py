"""Applies what the user set for a material and writes the pictures that everything else uses.

Usage: python -I finish_material.py REQUEST.json (see `FINISH` in `crates/core/src/material.rs`)
"""
import math
import sys
from pathlib import Path

# `python -I` leaves this folder out of the search path. At the end, it cannot hide other modules.
sys.path.append(str(Path(__file__).resolve().parent))

import protocol  # before everything that loads Blender
from protocol import ToolError

import numpy as np

import blender
import png

MAPS = ("base_color", "normal", "height", "roughness", "occlusion")


def finish(request):
    progress = protocol.Progress(["Read the maps", "Apply the settings", "Save the material"])
    relief, gloss = request["relief"], request["gloss"]
    if not (math.isfinite(relief) and math.isfinite(gloss)):
        raise ToolError("Relief and gloss must be numbers. Set them again.", f"relief: {relief}, gloss: {gloss}")

    progress.next()
    maps = {name: blender.pixels(blender.open_picture(request[name])) for name in MAPS}
    sizes = {name: values.shape[:2] for name, values in maps.items()}
    if len(set(sizes.values())) > 1:
        raise ToolError("The maps of this material do not belong together. Make them again.", str(sizes))

    progress.next()
    # The same formulas as in `Look` and `Metal`, which the preview uses.
    orm = np.stack(
        [
            maps["occlusion"][..., 0],
            _roughness(maps["roughness"][..., 0], gloss),
            _metal(maps["base_color"][..., :3], request["metal"]),
        ],
        axis=-1,
    )

    progress.next()
    folder = Path(request["output"])
    png.copy(request["base_color"], folder / "base_color.png")
    if relief == 1:
        png.copy(request["normal"], folder / "normal.png")
    else:
        blender.save_pixels(_relief(maps["normal"][..., :3], relief), folder / "normal.png")
    blender.save_pixels(orm, folder / "orm.png")
    if png.is_grey16(request["height"]):
        png.copy(request["height"], folder / "height.png")
    else:
        height = maps["height"][::-1, :, 0].clip(0, 1)
        png.write(folder / "height.png", np.rint(height * 65535).astype(np.uint16))
    return ["base_color.png", "normal.png", "orm.png", "height.png"]


def _roughness(measured, gloss):
    rough = (1 - measured) * -min(max(gloss, -1), 0)
    return (measured * (1 - min(max(gloss, 0), 1)) + rough).clip(0, 1)


def _metal(colour, kind):
    if kind != "grey_parts":
        return np.full(colour.shape[:2], {"none": 0, "all": 1}[kind], np.float32)
    high, low = colour.max(axis=-1), colour.min(axis=-1)
    colourful = (high - low) / np.maximum(high, 0.05)
    step = ((colourful - 0.2) / 0.25).clip(0, 1)
    return 1 - step * step * (3 - 2 * step)


def _relief(normal, strength):
    direction = normal * 2 - 1
    direction[..., :2] *= strength
    length = np.sqrt((direction**2).sum(axis=-1, keepdims=True))
    return direction / np.maximum(length, 1e-6) * 0.5 + 0.5


if __name__ == "__main__":
    protocol.run(finish, "The material could not be finished. Make its maps again and repeat this step.")
