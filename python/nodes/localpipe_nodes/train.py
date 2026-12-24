"""Trains a LoRA for Z-Image inside the engine.

ComfyUI has a training node of its own. This one differs in what matters for good results on one
graphics card: the loss does not neglect fine detail, stages are saved along the way, and a
training that was stopped goes on exactly where it was.
"""
import json
import logging
import statistics
import time
from pathlib import Path

import comfy.model_management
import comfy.utils
import torch
import torch.nn.functional as F
from comfy.weight_adapter.bypass import BypassInjectionManager
from comfy_api.latest import io
from safetensors.torch import save as packed
from torch.utils.checkpoint import checkpoint

from . import lora
from .pictures import as_tensor, read
from .shared import Problem, entries, replace, silent_parts

STATE = "state.pt"
FORMAT = 1
# So much is lost at most when the computer or the app stops without a warning.
SECONDS_BETWEEN_STATES = 120


def stage_name(step):
    return f"step_{step:05}.safetensors"


class Checkpointed:
    """Calculates the blocks of the model twice instead of keeping everything in memory."""

    def __init__(self, blocks):
        self.blocks = blocks

    def __enter__(self):
        for block in self.blocks:
            forward = block.forward
            block.forward = lambda *args, _forward=forward, **kwargs: checkpoint(
                _forward, *args, use_reentrant=False, **kwargs)

    def __exit__(self, *_):
        for block in self.blocks:
            # Uncovers the method of the class again.
            del block.forward


class Training:
    def __init__(self, folder, settings, model):
        self.folder, self.settings = Path(folder), settings
        self.learned = lora.create(model, settings["rank"], settings["seed"])
        self.parameters = [p for adapter in self.learned.values() for p in (adapter.down, adapter.up)]
        for adapter in self.learned.values():
            adapter.to(comfy.model_management.get_torch_device())
        self.optimiser = torch.optim.AdamW(
            self.parameters, lr=settings["learning_rate"], weight_decay=0.01)
        self.done, self.losses = 0, []
        self.saved, self.saved_at = 0, time.monotonic()

    def load(self):
        path = self.folder / STATE
        if not path.exists():
            return
        state = torch.load(path, map_location="cpu", weights_only=True)
        if state["format"] != FORMAT or state["settings"] != self.settings:
            raise Problem("The settings of this training were changed after it was started.")
        with torch.no_grad():
            for parameter, value in zip(self.parameters, state["weights"], strict=True):
                parameter.copy_(value)
        self.optimiser.load_state_dict(state["optimiser"])
        self.done = self.saved = state["done"]
        self.losses = state["losses"]

    def save(self):
        if self.saved == self.done:
            return
        state = {
            "format": FORMAT,
            "settings": self.settings,
            "weights": [parameter.detach().cpu() for parameter in self.parameters],
            "optimiser": self.optimiser.state_dict(),
            "done": self.done,
            "losses": self.losses,
        }
        replace(self.folder / STATE, lambda path: torch.save(state, path))
        self.saved, self.saved_at = self.done, time.monotonic()

    def save_sometimes(self):
        if time.monotonic() - self.saved_at >= SECONDS_BETWEEN_STATES:
            self.save()

    def finish(self):
        """Saves the last stage. The state is much larger and only needed to go on."""
        self.save_stage()
        (self.folder / STATE).unlink(missing_ok=True)
        self.saved = self.done

    def save_stage(self):
        metadata = {
            "modelspec.sai_model_spec": "1.0.0",
            "modelspec.architecture": "Z-Image",
            "ss_steps": str(self.done),
            "ss_network_dim": str(self.settings["rank"]),
        }
        tensors = lora.tensors(self.learned)
        replace(self.folder / stage_name(self.done),
                lambda path: path.write_bytes(packed(tensors, metadata)))


def order(count, seed, step):
    """Which picture is next. Every picture comes once before one comes again."""
    turn, place = divmod(step, count)
    generator = torch.Generator().manual_seed(seed * 1_000_003 + turn)
    return int(torch.randperm(count, generator=generator)[place])


def noise_level(generator, shift):
    """How much noise is added, from 0 to 1. Mostly medium, because the model learns most there."""
    level = torch.sigmoid(torch.randn((), generator=generator)).item()
    return shift * level / (1 + (shift - 1) * level)


def loss_of(model, picture, text, level, noise):
    """How far the model is from the direction that leads from the noise to the picture."""
    device = picture.device
    sigma = torch.tensor([level], device=device, dtype=torch.float32)
    noisy = level * noise + (1 - level) * picture
    clean = model.apply_model(
        noisy, sigma, c_crossattn=text, num_tokens=text.shape[1], transformer_options={})
    # The model answers with the clean picture. Its error is the wanted one times the noise level,
    # which would make errors at low noise, and so the fine detail, count for almost nothing.
    direction = (noisy - clean) / level
    return F.mse_loss(direction.float(), (noise - picture).float())


def encode(clip, vae, texts, images):
    """Texts and pictures as the model sees them. They are needed again and again."""
    conds, latents = [], []
    with torch.no_grad(), silent_parts():
        for text in texts:
            comfy.model_management.throw_exception_if_processing_interrupted()
            cond = clip.encode_from_tokens_scheduled(clip.tokenize(text))[0][0]
            conds.append(cond.detach().clone().cpu())
        for image in images:
            comfy.model_management.throw_exception_if_processing_interrupted()
            latents.append(vae.encode(as_tensor(image)).detach().clone().cpu())
    return conds, latents


def peak_memory(device):
    if device.type != "cuda":
        return {}
    return {"peak_reserved_gb": torch.cuda.max_memory_reserved(device) / 1e9,
            "peak_allocated_gb": torch.cuda.max_memory_allocated(device) / 1e9}


class LocalpipeTrainLora(io.ComfyNode):
    @classmethod
    def define_schema(cls):
        return io.Schema(
            node_id="LocalpipeTrainLora",
            display_name="Train LoRA (localpipe)",
            category="localpipe",
            is_output_node=True,
            inputs=[
                io.Model.Input("model"),
                io.Clip.Input("clip"),
                io.Vae.Input("vae"),
                io.String.Input("pictures", multiline=True, tooltip='JSON: [{"file": "...", "text": "..."}]'),
                io.String.Input("library", tooltip="The folder that the names of the pictures start in."),
                io.String.Input("folder", tooltip="Where the stages and the state are kept."),
                io.Int.Input("size", default=512, min=256, max=1536),
                io.Int.Input("steps", default=600, min=1, max=20000),
                io.Int.Input("save_every", default=100, min=1, max=20000),
                io.Int.Input("rank", default=16, min=1, max=128),
                io.Float.Input("learning_rate", default=4e-4, min=1e-7, max=1e-1, step=1e-7),
                io.Float.Input("shift", default=2.0, min=0.1, max=10.0),
                io.Int.Input("seed", default=0, min=0, max=2**32 - 1),
            ],
            outputs=[],
        )

    @classmethod
    def fingerprint_inputs(cls, **_):
        # What was done is in the folder and not in the cache of the engine.
        return time.time()

    @classmethod
    def execute(cls, model, clip, vae, pictures, library, folder, size, steps, save_every, rank,
                learning_rate, shift, seed):
        folder = Path(folder)
        folder.mkdir(parents=True, exist_ok=True)
        if (folder / stage_name(steps)).exists() and not (folder / STATE).exists():
            # The engine was stopped after the last step, but before anyone heard of it.
            return io.NodeOutput(ui={"training": [{"steps": steps}]})
        wanted = entries(pictures)
        # Not part of it: the number of steps, so that a paused training can be made longer, and all
        # absolute paths, so that it goes on after the library was moved.
        settings = {"pictures": wanted, "size": size, "rank": rank, "learning_rate": learning_rate,
                    "shift": shift, "seed": seed}
        # All of them before the slow part, so that a missing one is noticed at once.
        images = [read(library, entry["file"], size) for entry in wanted]
        with torch.inference_mode(False):
            texts, latents = encode(clip, vae, [entry["text"] for entry in wanted], images)
            # Not needed any more. A training is long, so other programs get the memory.
            comfy.model_management.unload_all_models()
            # A copy of its own that stays on the graphics card as a whole. Otherwise the engine may
            # move weights away between the way there and the way back, which needs the same ones.
            model = model.clone(disable_dynamic=True)
            model.set_model_compute_dtype(torch.bfloat16)
            model.model.requires_grad_(False)
            comfy.model_management.load_models_gpu([model], force_full_load=True)
            report = cls.train(model, texts, latents, folder, settings, steps, save_every)
        return io.NodeOutput(ui={"training": [report]})

    @staticmethod
    def train(patcher, texts, latents, folder, settings, steps, save_every):
        model, device = patcher.model, patcher.load_device
        latents = [model.process_latent_in(latent).to(device, torch.float32) for latent in latents]
        training = Training(folder, settings, model)
        training.load()
        bypass = BypassInjectionManager()
        for name, adapter in training.learned.items():
            bypass.add_adapter(name, adapter)
        injections = bypass.create_injections(model)
        progress = comfy.utils.ProgressBar(steps)
        times = []
        if device.type == "cuda":
            torch.cuda.reset_peak_memory_stats(device)
        # The order matters: the blocks are wrapped around the layers that learn.
        for injection in injections:
            injection.inject(patcher)
        comfy.model_management.in_training = True
        try:
            with Checkpointed(model.diffusion_model.layers), torch.enable_grad():
                progress.update_absolute(training.done)
                while training.done < steps:
                    step, began = training.done, time.monotonic()
                    which = order(len(latents), settings["seed"], step)
                    # From the number of the step, so that a stopped training needs no memory of it.
                    generator = torch.Generator().manual_seed(settings["seed"] * 1_000_003 + step)
                    picture = latents[which]
                    level = noise_level(generator, settings["shift"])
                    noise = torch.randn(picture.shape, generator=generator).to(device)
                    loss = loss_of(model, picture, texts[which].to(device), level, noise)
                    loss.backward()
                    torch.nn.utils.clip_grad_norm_(training.parameters, 1.0)
                    training.optimiser.step()
                    training.optimiser.zero_grad(set_to_none=True)
                    training.losses.append((which, level, loss.item()))
                    training.done += 1
                    times.append(time.monotonic() - began)
                    if training.done % save_every == 0 and training.done < steps:
                        training.save_stage()
                        training.save()
                    training.save_sometimes()
                    progress.update_absolute(training.done)
                    comfy.model_management.throw_exception_if_processing_interrupted()
            training.finish()
        finally:
            comfy.model_management.in_training = False
            for injection in injections:
                injection.eject(patcher)
            training.save()
        report = {
            "steps": training.done,
            "seconds_per_step": statistics.median(times) if times else None,
            **peak_memory(device),
        }
        logging.info("Training: %s", json.dumps(report))
        return report
