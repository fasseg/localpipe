"""The nodes that localpipe adds to its engine."""
from comfy_api.latest import ComfyExtension

from .describe import LocalpipeDescribePictures
from .train import LocalpipeTrainLora


class Localpipe(ComfyExtension):
    async def get_node_list(self):
        return [LocalpipeTrainLora, LocalpipeDescribePictures]


async def comfy_entrypoint():
    return Localpipe()
