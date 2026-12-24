"""The weights that a training learns, and their file format."""
import math

import torch
import torch.nn.functional as F
from comfy.weight_adapter.base import WeightAdapterTrainBase

PREFIX = "diffusion_model."
# Attention and feed-forward of the main blocks. The rest of the model stays as it is.
PARTS = ("attention.qkv", "attention.out", "feed_forward.w1", "feed_forward.w2", "feed_forward.w3")


class Learned(WeightAdapterTrainBase):
    """What is added to the output of one layer: x -> up(down(x)).

    The strength of a LoRA is alpha / rank. Both are the same here, so it is always 1.
    """

    def __init__(self, inside, outside, rank, generator):
        super().__init__()
        self.rank = rank
        down = torch.empty(rank, inside)
        # The same start as in other trainers: random and zero, so that nothing changes at first.
        torch.nn.init.kaiming_uniform_(down, a=math.sqrt(5), generator=generator)
        self.down = torch.nn.Parameter(down)
        self.up = torch.nn.Parameter(torch.zeros(outside, rank))

    def h(self, x, base_out):
        # Stored with full precision, because the steps of the optimiser are tiny.
        small = F.linear(x, self.down.to(x.dtype))
        return F.linear(small, self.up.to(x.dtype)).to(base_out.dtype)


def layers(model):
    """The names of all layers that learn, in a fixed order."""
    count = len(model.diffusion_model.layers)
    return [f"{PREFIX}layers.{index}.{part}" for index in range(count) for part in PARTS]


def create(model, rank, seed):
    generator = torch.Generator().manual_seed(seed)
    learned = {}
    for name in layers(model):
        layer = model.get_submodule(name)
        outside, inside = layer.weight.shape
        learned[name] = Learned(inside, outside, rank, generator)
    return learned


def tensors(learned, dtype=torch.bfloat16):
    """The LoRA as it is written to a file."""
    result = {}
    for name, adapter in learned.items():
        result[f"{name}.lora_down.weight"] = adapter.down.detach().to("cpu", dtype).contiguous()
        result[f"{name}.lora_up.weight"] = adapter.up.detach().to("cpu", dtype).contiguous()
        result[f"{name}.alpha"] = torch.tensor(float(adapter.rank))
    return result
