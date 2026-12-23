"""How deep the relief of a material is. Its height map only says what is high and what is low."""
import numpy as np

# Measured over this many pixels, because every map has some noise of its own.
REACH = 4
# Steeper places say more about the limits of a normal map than about the surface.
STEEPEST = 4.0


def depth(height, normal, size):
    """Metres between black and white in the height map.

    Both maps know the slopes of the surface, the normal map in metres per metre and the height map
    in shades per metre. The depth is the factor between them that fits best everywhere.
    `height` has one value per pixel, `normal` three, both from 0 to 1 with rows from bottom to top.
    `size` is what the maps cover, in metres.
    """
    directions = normal[..., :3] * 2 - 1
    upright = np.maximum(directions[..., 2], 1e-3)
    step = size / height.shape[1] * REACH
    wanted, known = [], []
    for axis, channel in ((1, 0), (0, 1)):
        slopes = (-directions[..., channel] / upright).clip(-STEEPEST, STEEPEST)
        lines, slopes = (_strips(np.moveaxis(values, axis, 1)) for values in (height, slopes))
        known.append(np.diff(lines[:, ::REACH], axis=1).ravel() / step)
        # The average slope between the same two places. Nothing is needed from beyond the edges.
        between = (slopes[:, 1:] + slopes[:, :-1]) / 2
        count = known[-1].size // len(lines)
        wanted.append(between[:, : count * REACH].reshape(len(lines), count, REACH).mean(axis=2).ravel())
    wanted, known = np.concatenate(wanted).astype(float), np.concatenate(known).astype(float)
    # Never negative: that would turn bumps into dents.
    return max(float(wanted @ known) / max(float(known @ known), 1e-12), 0.0)


def _strips(values):
    """The averages of neighbouring rows."""
    count = len(values) // REACH
    return values[: count * REACH].reshape(count, REACH, -1).mean(axis=1)
