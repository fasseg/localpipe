"""Writing PNG files without losing anything: Blender would round 16 bits, change colours and take
seconds for a large picture."""
import os
import struct
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np

from protocol import ToolError

SIGNATURE = b"\x89PNG\r\n\x1a\n"
# What a picture needs to look the same. The engine also stores the complete prompt in its files.
NEEDED = {b"IHDR", b"PLTE", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"IDAT", b"IEND"}
COLOUR_TYPES = {1: 0, 3: 2, 4: 6}
# Deflate looks back this far, so a part that knows as much of the part before is as small as in one go.
WINDOW = 32768
LEVEL = 5  # as small as the pictures of the engine; more takes seconds


def write(path, pixels):
    """Saves rows from top to bottom with one, three or four values of 8 or 16 bits per pixel."""
    height, width = pixels.shape[:2]
    channels = pixels.shape[2] if pixels.ndim == 3 else 1
    depth = pixels.dtype.itemsize * 8
    header = struct.pack(">IIBBBBB", width, height, depth, COLOUR_TYPES[channels], 0, 0, 0)
    rows = np.frombuffer(pixels.astype(pixels.dtype.newbyteorder(">")).tobytes(), np.uint8).reshape(height, -1)
    data = _compressed(_filtered(rows, channels * depth // 8).tobytes())
    chunks = [(b"IHDR", header), (b"IDAT", data), (b"IEND", b"")]
    Path(path).write_bytes(SIGNATURE + b"".join(_chunk(*chunk) for chunk in chunks))


def copy(source, target):
    """Copies a PNG with exactly the same pixels, but without texts and other notes in it."""
    Path(target).write_bytes(SIGNATURE + b"".join(_chunk(*chunk) for chunk in _chunks(source) if chunk[0] in NEEDED))


def is_grey16(path):
    header = _chunks(path)[0][1]
    return (header[8], header[9]) == (16, 0)


def _chunks(path):
    content = Path(path).read_bytes()
    found, start = [], len(SIGNATURE)
    while content.startswith(SIGNATURE) and start + 12 <= len(content):
        length = struct.unpack_from(">I", content, start)[0]
        found.append((content[start + 4 : start + 8], content[start + 8 : start + 8 + length]))
        start += length + 12
    if not found or found[0][0] != b"IHDR" or found[-1][0] != b"IEND":
        raise ToolError("A picture of this material is damaged. Make its maps again.", f"no complete PNG: {path}")
    return found


def _chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(data, zlib.crc32(kind)))


def _filtered(rows, step):
    """The rows as differences to their neighbours, in the one of two ways that gives smaller numbers."""
    above = np.zeros_like(rows)
    above[1:] = rows[:-1]
    left = np.zeros_like(rows)
    left[:, step:] = rows[:, :-step]
    average = ((left.astype(np.uint16) + above) >> 1).astype(np.uint8)
    ways = {2: rows - above, 3: rows - average}
    number = min(ways, key=lambda way: np.abs(ways[way][::8].astype(np.int8).astype(int)).sum())
    return np.column_stack([np.full(len(rows), number, np.uint8), ways[number]])


def _compressed(data):
    """What `zlib.compress` gives, but made by all processor cores."""
    size = max(len(data) // (os.cpu_count() or 1) + 1, 1 << 18)
    starts = range(0, len(data), size)

    def part(start):
        known = data[max(start - WINDOW, 0) : start]
        packer = zlib.compressobj(LEVEL, zlib.DEFLATED, -15, 9, zlib.Z_DEFAULT_STRATEGY, known)
        packed = packer.compress(data[start : start + size])
        return packed + packer.flush(zlib.Z_FINISH if start == starts[-1] else zlib.Z_SYNC_FLUSH)

    with ThreadPoolExecutor() as pool:
        return b"\x78\x9c" + b"".join(pool.map(part, starts)) + struct.pack(">I", zlib.adler32(data))
