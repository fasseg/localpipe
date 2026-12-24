"""What all nodes of the pack need."""
import json
import os
from contextlib import contextmanager

import comfy.model_management
import comfy.utils


class Problem(Exception):
    """A failure whose text is a sentence for the user."""


def entries(text):
    """The pictures that the app sends: a list of {"file": ..., "text": ...}."""
    found = json.loads(text) if text.strip() else []
    if not found:
        raise Problem("There are no pictures.")
    return found


def replace(path, write):
    """Writes a file so that a crash never leaves half of it."""
    part = path.with_name(path.name + ".part")
    try:
        write(part)
        with open(part, "rb") as written:
            os.fsync(written.fileno())
        os.replace(part, path)
    except BaseException:
        # Usually the disk is full, and half a file would keep it that way.
        part.unlink(missing_ok=True)
        raise


@contextmanager
def silent_parts():
    """Hides the progress of everything that is called, so that the bar counts one thing only.

    The parts still notice through it that the job was cancelled.
    """
    def hook(*_, **__):
        comfy.model_management.throw_exception_if_processing_interrupted()

    shown = comfy.utils.PROGRESS_BAR_HOOK
    comfy.utils.set_progress_bar_global_hook(hook)
    try:
        yield
    finally:
        comfy.utils.set_progress_bar_global_hook(shown)
