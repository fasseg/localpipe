"""Describes the pictures of a training with a model that can see."""
import json
import logging
import time
from contextlib import contextmanager
from pathlib import Path

import comfy.model_management
import comfy.utils
import torch
from comfy_api.latest import io

from .pictures import as_tensor, read, scaled
from .shared import Problem, entries, replace, silent_parts
from .wording import MEDIUM, QUESTIONS, RULES, WITH_MEDIUM, clean, medium, with_medium

TEXTS = "texts.json"
# Enough to see everything that a description mentions.
SIZE = 768
# Enough to tell a photo from a drawing, in less than half the time.
SIZE_FOR_MEDIUM = 512
# About twice as much as a good description needs.
MOST_TOKENS = 120


@contextmanager
def quick_patches(model):
    """Lets the model cut pictures into patches with a matrix product.

    The model uses a 3D convolution for it, with the same result. But that takes 9 seconds for every
    picture on an AMD card, and this a few milliseconds.
    """
    def cut(patches, weight, bias, **_):
        return torch.nn.functional.linear(patches.flatten(1), weight.flatten(1), bias)

    cutters = [part for part in model.modules()
               if isinstance(part, torch.nn.Conv3d) and part.stride == part.kernel_size]
    for cutter in cutters:
        cutter._conv_forward = cut
    try:
        yield
    finally:
        for cutter in cutters:
            # Uncovers the method of the class again.
            del cutter._conv_forward


def ask(clip, picture, question, rules=""):
    """The answer, and whether it was longer than allowed."""
    tokens = clip.tokenize(question, images=[as_tensor(picture)], system_prompt=rules)
    # Always the most likely word, so that the same picture gets the same answer again.
    with quick_patches(clip.cond_stage_model):
        answer = clip.generate(tokens, do_sample=False, max_length=MOST_TOKENS)
    return clip.decode(answer), len(answer) >= MOST_TOKENS


def describe(clip, picture, subject):
    text = clean(*ask(clip, picture, QUESTIONS[subject], RULES))
    if not text:
        raise Problem("The model gave no answer.")
    if subject in WITH_MEDIUM:
        answer, _ = ask(clip, scaled(picture, SIZE_FOR_MEDIUM), MEDIUM)
        text = with_medium(text, medium(answer))
    return text


class LocalpipeDescribePictures(io.ComfyNode):
    @classmethod
    def define_schema(cls):
        return io.Schema(
            node_id="LocalpipeDescribePictures",
            display_name="Describe pictures (localpipe)",
            category="localpipe",
            is_output_node=True,
            inputs=[
                io.Clip.Input("clip"),
                io.String.Input("pictures", multiline=True, tooltip='JSON: [{"file": "...", "text": "..."}]'),
                io.String.Input("library", tooltip="The folder that the names of the pictures start in."),
                io.String.Input("folder", tooltip=f"Where {TEXTS} is written."),
                io.Combo.Input("subject", options=list(QUESTIONS)),
            ],
            outputs=[],
        )

    @classmethod
    def fingerprint_inputs(cls, **_):
        # The answers are in the folder and not in the cache of the engine.
        return time.time()

    @classmethod
    def execute(cls, clip, pictures, library, folder, subject):
        wanted, finished = entries(pictures), []
        folder = Path(folder)
        folder.mkdir(parents=True, exist_ok=True)
        progress = comfy.utils.ProgressBar(len(wanted))
        progress.update_absolute(0)
        for number, entry in enumerate(wanted, 1):
            comfy.model_management.throw_exception_if_processing_interrupted()
            file, began = entry["file"], time.monotonic()
            try:
                with silent_parts():
                    text = describe(clip, read(library, file, SIZE), subject)
            except Exception as cause:
                # That would happen with all others, too, and the app knows what to advise.
                if comfy.model_management.is_oom(cause):
                    raise
                logging.warning("No description for %s: %s", file, cause,
                                exc_info=not isinstance(cause, Problem))
            else:
                logging.info("Described %s in %.1f s", file, time.monotonic() - began)
                finished.append({"file": file, "text": text})
                content = json.dumps(finished, ensure_ascii=False, indent=1)
                replace(folder / TEXTS, lambda path: path.write_text(content, encoding="utf-8"))
            progress.update_absolute(number)
        if not finished:
            raise Problem("None of the pictures could be described.")
        return io.NodeOutput(ui={"described": [len(finished)]})
