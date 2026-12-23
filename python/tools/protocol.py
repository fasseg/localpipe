"""How the tools talk to the app: one JSON object per line on standard output.

Import this before `bpy`: Blender and CoACD also write to standard output, so this module keeps the
real one for itself and sends everything else to standard error.
"""
import json
import os
import sys
import traceback
from pathlib import Path

_to_app = os.fdopen(os.dup(sys.stdout.fileno()), "w", encoding="utf-8")
os.dup2(sys.stderr.fileno(), sys.stdout.fileno())


class ToolError(Exception):
    """A failure that the user can understand. `message` says what to do next."""

    def __init__(self, message, detail=""):
        super().__init__(message)
        self.message = message
        self.detail = detail or message


class Progress:
    """Announces the stages of a job. The names are shown to the user."""

    def __init__(self, stages):
        self._stages = list(stages)
        self._step = 0

    def next(self):
        stage = self._stages[self._step]
        self._step += 1
        _send({"stage": stage, "step": self._step, "steps": len(self._stages)})


def run(work, failure):
    """Calls `work(request)` and reports the files it returns.

    `failure` is the message for everything that is not a `ToolError`.
    """
    try:
        request = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
        _send({"files": work(request)})
    except ToolError as error:
        _fail(error.message, error.detail)
    except Exception:
        _fail(failure, traceback.format_exc())


def _fail(message, detail):
    _send({"error": message, "detail": detail})
    sys.exit(1)


def _send(message):
    print(json.dumps(message), file=_to_app, flush=True)
