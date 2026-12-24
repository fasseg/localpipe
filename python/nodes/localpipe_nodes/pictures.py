"""Reads the pictures of a training."""
import math
from pathlib import Path

import numpy as np
import torch
from PIL import Image, ImageOps

from .shared import Problem

# The image model works on squares of this many pixels.
GRID = 16
SMALLEST = 256


def fitted(width, height, size):
    """The size to use a picture at: about size x size pixels in all, and the same shape. Only
    pictures with a very short side are enlarged."""
    scale = min(1.0, size / math.sqrt(width * height))
    scale = max(scale, SMALLEST / min(width, height))
    return tuple(max(SMALLEST, round(side * scale / GRID) * GRID) for side in (width, height))


def read(library, file, size):
    """The scaled picture, upright and on white where it is transparent."""
    path = Path(library) / file
    if not path.is_file():
        raise Problem(f'The picture "{file}" is missing.')
    try:
        with Image.open(path) as opened:
            picture = ImageOps.exif_transpose(opened)
            if picture.has_transparency_data:
                picture = picture.convert("RGBA")
                ground = Image.new("RGBA", picture.size, "white")
                picture = Image.alpha_composite(ground, picture)
            picture = picture.convert("RGB")
    except Exception as cause:  # Every format has errors of its own.
        raise Problem(f'The picture "{file}" could not be read. It may be damaged.') from cause
    return scaled(picture, size)


def scaled(picture, size):
    # Cuts off the few pixels by which the shape differs after rounding.
    return ImageOps.fit(picture, fitted(*picture.size, size), Image.Resampling.LANCZOS)


def as_tensor(picture):
    """The picture as ComfyUI wants it: 1 x height x width x 3, from 0 to 1."""
    return torch.from_numpy(np.asarray(picture, dtype=np.float32) / 255.0)[None]
