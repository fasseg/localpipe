"""The nodes that localpipe adds to its engine: pictures, training on a tiny model, descriptions.

They need the packages of the engine, but no graphics card and no model files. Run with:
          runtime/venv-engine/bin/python python/tests/test_nodes.py
The other tests in this folder run in another environment, where this file skips itself.
"""
import gc
import importlib.util
import json
import os
import re
import shutil
import sys
import tempfile
import unittest
import weakref
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
ENGINE = ROOT / "runtime/ComfyUI"
if importlib.util.find_spec("torch") is None or not ENGINE.is_dir():
    raise unittest.SkipTest("needs the environment of the engine")

# The graphics card may be busy, and the results shall be the same everywhere.
os.environ["HIP_VISIBLE_DEVICES"] = os.environ["CUDA_VISIBLE_DEVICES"] = ""
sys.path[:0] = [str(ENGINE), str(ROOT / "python/nodes")]

from comfy.cli_args import args  # noqa: E402

args.cpu = True

import comfy.model_management  # noqa: E402
import comfy.model_patcher  # noqa: E402
import comfy.ops  # noqa: E402
import comfy.utils  # noqa: E402
import torch  # noqa: E402
from localpipe_nodes import describe, pictures, shared, train, wording  # noqa: E402
from PIL import Image  # noqa: E402
from safetensors import safe_open  # noqa: E402
from safetensors.torch import load_file  # noqa: E402

CPU = torch.device("cpu")
Interrupted = comfy.model_management.InterruptProcessingException
STEPS = 9


class Block(torch.nn.Module):
    def __init__(self):
        super().__init__()
        self.attention = torch.nn.ModuleDict(
            {"qkv": torch.nn.Linear(8, 24), "out": torch.nn.Linear(24, 8)})
        self.feed_forward = torch.nn.ModuleDict(
            {"w1": torch.nn.Linear(8, 16), "w2": torch.nn.Linear(16, 8), "w3": torch.nn.Linear(8, 16)})

    def forward(self, x, text):
        x = x + self.attention["out"](torch.tanh(self.attention["qkv"](x + text)))
        w = self.feed_forward
        return x + w["w2"](torch.nn.functional.silu(w["w1"](x)) * w["w3"](x))


class TinyModel(torch.nn.Module):
    """Has the layers of Z-Image that learn, with a few weights each."""

    def __init__(self):
        super().__init__()
        self.diffusion_model = torch.nn.Module()
        self.diffusion_model.layers = torch.nn.ModuleList([Block(), Block()])
        self.manual_cast_dtype = None
        self.device = CPU
        self.seen = []
        self.before_step = lambda _number: None

    def process_latent_in(self, latent):
        return latent * 0.5

    def apply_model(self, noisy, sigma, c_crossattn, num_tokens, transformer_options):
        self.seen.append((tuple(noisy.shape), c_crossattn[0, 0, 0].item()))
        self.before_step(len(self.seen))
        x = noisy.movedim(1, -1).to(torch.bfloat16)
        for layer in self.diffusion_model.layers:
            x = layer(x, c_crossattn.mean().to(x.dtype))
        return x.movedim(-1, 1).float()


class TextEncoder:
    """The text "3" becomes a tensor full of threes."""

    def __init__(self):
        self.calls = 0

    def tokenize(self, text):
        return float(text)

    def encode_from_tokens_scheduled(self, number):
        self.calls += 1
        return [[torch.full((1, 5, 4), number), {}]]


class PictureEncoder:
    def encode(self, picture):
        # The real one shows progress of its own when it has to work in tiles.
        comfy.utils.ProgressBar(7).update(3)
        small = torch.nn.functional.avg_pool2d(picture.movedim(-1, 1), 64)
        return torch.cat([small, small, small[:, :2]], dim=1)


class Folder(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.addCleanup(comfy.model_management.interrupt_current_processing, False)
        self.library = Path(temporary.name) / "library"
        (self.library / "inputs").mkdir(parents=True)

    def picture(self, name, size=(256, 256), colour=(200, 100, 50), **options):
        Image.new("RGB", size, colour).save(self.library / "inputs" / name, **options)
        return f"inputs/{name}"

    def progress(self):
        """Everything that is shown to the user from now on, without leaving anything out."""
        shown = []
        self.enterContext(mock.patch.object(comfy.utils, "PROGRESS_THROTTLE_MIN_INTERVAL", 0))
        self.enterContext(mock.patch.object(
            comfy.utils, "PROGRESS_BAR_HOOK", lambda value, total, *_, **__: shown.append((value, total))))
        return shown


class Pictures(Folder):
    def test_sizes_keep_the_shape_and_the_grid(self):
        for (width, height, size), expected in {
            (1024, 1024, 512): (512, 512),
            (2000, 1000, 512): (720, 368),
            (1000, 2000, 768): (544, 1088),
            (300, 300, 512): (304, 304),  # not enlarged
            (100, 100, 512): (256, 256),  # the model needs that much
            (4000, 100, 512): (10240, 256),
        }.items():
            with self.subTest(width=width, height=height, size=size):
                self.assertEqual(pictures.fitted(width, height, size), expected)

    def test_a_picture_becomes_a_tensor(self):
        tensor = pictures.as_tensor(pictures.read(self.library, self.picture("a.png", (640, 320)), 256))
        self.assertEqual(tensor.shape, (1, 256, 512, 3))
        self.assertEqual(tensor.dtype, torch.float32)
        torch.testing.assert_close(tensor[0, 9, 9], torch.tensor([200, 100, 50]) / 255)

    def test_transparent_parts_become_white(self):
        for mode in ("RGBA", "LA", "P"):
            with self.subTest(mode=mode):
                picture = Image.new("RGBA", (256, 256), (0, 0, 0, 0))
                picture.paste((0, 0, 0, 255), (128, 0, 256, 256))
                picture.convert(mode).save(self.library / "clear.png")
                read = pictures.read(self.library, "clear.png", 256)
                self.assertEqual((read.getpixel((20, 99)), read.getpixel((230, 99))),
                                 ((255, 255, 255), (0, 0, 0)))

    def test_a_rotated_photo_is_upright(self):
        photo = Image.new("RGB", (512, 256), "black")
        photo.paste("white", (0, 0, 256, 256))
        exif = Image.Exif()
        exif[0x0112] = 6  # turn it to the right, so that its left side is on top
        photo.save(self.library / "photo.jpg", exif=exif)
        read = pictures.read(self.library, "photo.jpg", 362)
        self.assertEqual(read.size, (256, 512))
        self.assertGreater(read.getpixel((128, 60))[0], 250)
        self.assertLess(read.getpixel((128, 450))[0], 5)

    def test_every_picture_comes_once_before_one_comes_again(self):
        turns = [[train.order(5, 3, turn * 5 + place) for place in range(5)] for turn in range(4)]
        self.assertTrue(all(sorted(turn) == list(range(5)) for turn in turns))
        self.assertGreater(len({tuple(turn) for turn in turns}), 1)
        self.assertEqual(turns[2], [train.order(5, 3, 10 + place) for place in range(5)])

    def test_files_are_replaced_as_a_whole(self):
        path = self.library / "file"
        path.write_text("old")

        def fail(part):
            part.write_text("half")
            raise OSError("No space left on device")

        with self.assertRaises(OSError):
            shared.replace(path, fail)
        self.assertEqual([(file.name, file.read_text()) for file in self.library.glob("file*")],
                         [("file", "old")])


class Training(Folder):
    def setUp(self):
        super().setUp()
        # Different shapes, so that one can tell from the outside which picture is used.
        self.entries = [{"file": self.picture(f"{i}.png", (256 + 64 * i, 256), (60 * i, 90, 200)),
                         "text": str(i)} for i in range(3)]
        self.folder = self.library / "trainings/3/run-7"
        self.weights = None

    def run_node(self, folder=None, before_step=None, library=None, clip=None, vae=None, **changes):
        """Like the engine does. Returns the model, and keeps the weights in full precision."""
        torch.manual_seed(5)
        model = TinyModel().to(torch.bfloat16)
        model.before_step = before_step or model.before_step
        patcher = comfy.model_patcher.ModelPatcher(model, load_device=CPU, offload_device=CPU)
        inputs = {"pictures": json.dumps(self.entries), "size": 512, "steps": STEPS, "save_every": 4,
                  "rank": 4, "learning_rate": 1e-2, "shift": 2.0, "seed": 11, **changes}
        finish = train.Training.finish

        def finished(training):
            self.weights = [parameter.detach().clone() for parameter in training.parameters]
            finish(training)

        self.model = model
        # Otherwise ComfyUI wonders later why the model still exists.
        self.addCleanup(comfy.model_management.current_loaded_models.clear)
        with mock.patch.object(train.Training, "finish", finished), torch.inference_mode():
            result = train.LocalpipeTrainLora.execute(
                model=patcher, clip=clip or TextEncoder(), vae=vae or PictureEncoder(),
                library=str(library or self.library), folder=str(folder or self.folder), **inputs)
        return result.ui["training"][0]

    def stop_at(self, step, **changes):
        def before_step(number):
            if number == step:
                comfy.model_management.interrupt_current_processing()

        with self.assertRaises(Interrupted):
            self.run_node(before_step=before_step, **changes)

    def in_one_run(self):
        self.run_node(folder=self.library / "whole")
        return self.weights

    def state(self, folder=None):
        path = (folder or self.folder) / train.STATE
        return torch.load(path, weights_only=True) if path.exists() else None

    def files(self, folder=None):
        return sorted(path.name for path in (folder or self.folder).iterdir())

    def assert_same(self, first, second):
        self.assertEqual(len(first), 2 * 2 * 5)
        self.assertTrue(all(torch.equal(a, b) for a, b in zip(first, second, strict=True)))

    def test_a_run_saves_its_stages_and_removes_its_state(self):
        report = self.run_node()
        self.assertEqual(report["steps"], STEPS)
        self.assertEqual(self.files(), [f"step_{step:05}.safetensors" for step in (4, 8, 9)])
        self.assertGreater(min(up.abs().max() for up in self.weights[1::2]), 0)
        self.assertFalse(comfy.model_management.in_training)

    def test_the_state_is_there_until_the_last_stage_is_saved(self):
        with mock.patch.object(train.Training, "save_stage", side_effect=[None, None, OSError("full")]), \
                self.assertRaises(OSError):
            self.run_node()
        self.assertEqual(self.state()["done"], STEPS)
        expected = self.weights
        self.run_node()
        self.assert_same(self.weights, expected)
        self.assertEqual(self.model.seen, [])
        self.assertEqual(self.files(), ["step_00009.safetensors"])

    def test_a_finished_run_is_not_repeated(self):
        self.run_node()
        before = {name: (self.folder / name).read_bytes() for name in self.files()}
        self.assertEqual(self.run_node(), {"steps": STEPS})
        self.assertEqual(self.model.seen, [])
        self.assertEqual({name: (self.folder / name).read_bytes() for name in self.files()}, before)

    def test_the_model_itself_stays_as_it_is(self):
        self.run_node()
        torch.manual_seed(5)
        untouched = TinyModel().to(torch.bfloat16)
        for name, value in self.model.state_dict().items():
            self.assertTrue(torch.equal(value, untouched.state_dict()[name]), name)
        x = torch.ones(1, 3, 8, dtype=torch.bfloat16)
        for block, same in zip(self.model.diffusion_model.layers, untouched.diffusion_model.layers):
            self.assertTrue(torch.equal(block(x, 0), same(x, 0)))

    def test_the_memory_is_free_afterwards(self):
        for run in (lambda: self.stop_at(3), self.run_node):
            run()
            model, self.model = weakref.ref(self.model), None
            # ComfyUI does the same before it loads the next model.
            gc.collect()
            self.assertIsNone(model())

    def test_every_picture_comes_with_its_own_text(self):
        self.run_node()
        self.assertEqual(len(self.model.seen), STEPS)
        self.assertEqual({shape[3] - 4 for shape, _ in self.model.seen}, {0, 1, 2})
        self.assertTrue(all(shape == (1, 8, 4, 4 + text) for shape, text in self.model.seen))

    def test_a_stopped_run_goes_on_as_if_nothing_had_happened(self):
        expected = self.in_one_run()
        for step in (1, 4, 6, STEPS):
            with self.subTest(step=step):
                folder = self.library / f"stopped-{step}"
                self.stop_at(step, folder=folder)
                self.assertEqual(self.state(folder)["done"], step)
                self.assertFalse(comfy.model_management.in_training)
                self.run_node(folder=folder)
                self.assertEqual(len(self.model.seen), STEPS - step)
                self.assert_same(self.weights, expected)
                self.assertEqual(self.files(folder), self.files(self.library / "whole"))
                for name in self.files(folder):
                    stage, same = load_file(folder / name), load_file(self.library / "whole" / name)
                    self.assertEqual(stage.keys(), same.keys())
                    self.assertTrue(all(torch.equal(stage[key], same[key]) for key in same))

    def test_a_run_can_be_stopped_again_and_again(self):
        expected = self.in_one_run()
        for _ in range(3):
            self.stop_at(2)
        self.run_node()
        self.assertEqual(len(self.model.seen), STEPS - 6)
        self.assert_same(self.weights, expected)

    def test_a_failure_in_the_middle_keeps_what_was_learned(self):
        expected = self.in_one_run()

        def before_step(number):
            if number == 6:
                raise torch.cuda.OutOfMemoryError("HIP out of memory")

        with self.assertRaises(torch.cuda.OutOfMemoryError):
            self.run_node(before_step=before_step)
        self.assertEqual(self.state()["done"], 5)
        self.run_node()
        self.assert_same(self.weights, expected)

    def test_the_state_is_saved_every_two_minutes(self):
        expected = self.in_one_run()
        now, on_disk, crashed = [1000.0], [], self.library / "crashed"

        def before_step(number):
            state = self.state()
            on_disk.append(state and state["done"])
            now[0] += 50  # So long takes a step.
            if number == 6:
                # The computer stops here, and nothing more can be saved.
                shutil.copytree(self.folder, crashed)

        with mock.patch.object(train.time, "monotonic", lambda: now[0]):
            self.run_node(before_step=before_step, save_every=100)
        self.assertEqual(on_disk, [None, None, None, 3, 3, 3, 6, 6, 6])
        self.assert_same(self.weights, expected)
        self.assertEqual(self.files(), ["step_00009.safetensors"])

        self.run_node(folder=crashed, save_every=100)
        self.assertEqual(len(self.model.seen), STEPS - 3)
        self.assert_same(self.weights, expected)

    def test_a_stage_counts_as_saving_the_state(self):
        now, saved, save = [0.0], [], train.Training.save

        def before_step(_number):
            now[0] += 50

        def spy(training):
            if training.saved != training.done:
                saved.append(training.done)
            save(training)

        with mock.patch.object(train.time, "monotonic", lambda: now[0]), \
                mock.patch.object(train.Training, "save", spy):
            self.run_node(before_step=before_step, save_every=2)
        self.assertEqual(saved, [2, 4, 6, 8])

    def test_a_moved_library_goes_on(self):
        expected = self.in_one_run()
        self.stop_at(5)
        moved = self.library.with_name("moved")
        self.library.rename(moved)
        self.run_node(library=moved, folder=moved / "trainings/3/run-7")
        self.assertEqual(len(self.model.seen), STEPS - 5)
        self.assert_same(self.weights, expected)

    def test_the_state_knows_no_absolute_path(self):
        self.stop_at(2)
        self.assertNotIn(str(self.library), json.dumps(self.state()["settings"]))

    def test_changed_settings_are_refused(self):
        self.stop_at(5)
        other_text = [{**self.entries[0], "text": "9"}, *self.entries[1:]]
        for name, value in {
            "size": 768, "rank": 8, "learning_rate": 1e-3, "shift": 3.0, "seed": 12,
            "pictures": json.dumps(other_text), }.items():
            with self.subTest(name=name), self.assertRaisesRegex(shared.Problem, "settings .* changed"):
                self.run_node(**{name: value})
        self.assertEqual(self.state()["done"], 5)

    def test_a_paused_run_can_get_another_length(self):
        self.stop_at(5)
        self.run_node(steps=12, save_every=6)
        self.assertEqual(self.files(), [f"step_{step:05}.safetensors" for step in (4, 6, 12)])
        shutil.rmtree(self.folder)
        self.stop_at(6)
        self.run_node(steps=5)
        self.assertEqual(self.files(), [f"step_{step:05}.safetensors" for step in (4, 6)])

    def test_a_stage_is_a_lora_for_z_image(self):
        self.run_node()
        with safe_open(self.folder / "step_00008.safetensors", "pt") as stage:
            self.assertEqual(stage.metadata(), {
                "modelspec.sai_model_spec": "1.0.0", "modelspec.architecture": "Z-Image",
                "ss_steps": "8", "ss_network_dim": "4"})
            name = "diffusion_model.layers.1.feed_forward.w2"
            self.assertEqual(len(stage.keys()), 2 * 5 * 3)
            self.assertEqual(stage.get_tensor(f"{name}.lora_down.weight").shape, (4, 16))
            self.assertEqual(stage.get_tensor(f"{name}.lora_up.weight").shape, (8, 4))
            self.assertEqual(stage.get_tensor(f"{name}.alpha"), 4.0)

    def test_the_bar_counts_steps_only(self):
        shown = self.progress()
        self.stop_at(5)
        self.assertEqual(shown, [(step, STEPS) for step in range(6)])
        shown.clear()
        self.run_node()
        self.assertEqual(shown, [(step, STEPS) for step in range(5, STEPS + 1)])

    def test_a_bad_picture_is_named_before_anything_starts(self):
        (self.library / "inputs/1.png").write_bytes(b"not a picture")
        clip = TextEncoder()
        with self.assertRaises(shared.Problem) as failure:
            self.run_node(clip=clip)
        self.assertEqual(str(failure.exception),
                         'The picture "inputs/1.png" could not be read. It may be damaged.')
        (self.library / "inputs/1.png").unlink()
        with self.assertRaises(shared.Problem) as failure:
            self.run_node(clip=clip)
        self.assertEqual(str(failure.exception), 'The picture "inputs/1.png" is missing.')
        self.assertEqual((clip.calls, self.model.seen, self.files()), (0, [], []))

    def test_a_damaged_end_of_a_picture_is_noticed(self):
        path = self.library / self.picture("noise.png")
        Image.effect_noise((400, 400), 90).save(path)
        path.write_bytes(path.read_bytes()[:20_000])
        with self.assertRaisesRegex(shared.Problem, "could not be read"):
            pictures.read(self.library, "inputs/noise.png", 512)

    def test_without_pictures_there_is_a_sentence(self):
        for nothing in ("", "[]"):
            with self.assertRaisesRegex(shared.Problem, "no pictures"):
                self.run_node(pictures=nothing)

    def test_it_can_be_stopped_while_it_prepares(self):
        class Slow(PictureEncoder):
            def encode(self, picture):
                comfy.model_management.interrupt_current_processing()
                return super().encode(picture)

        with self.assertRaises(Interrupted):
            self.run_node(vae=Slow())
        self.assertEqual((self.model.seen, self.files()), ([], []))
        self.run_node()
        self.assertEqual(len(self.model.seen), STEPS)


class VisionModel:
    """Answers with what it is told to: a text, or something to do."""

    def __init__(self, *answers, medium="photo"):
        self.answers, self.medium, self.asked = list(answers), medium, []
        self.cond_stage_model = torch.nn.Module()

    def tokenize(self, question, images, system_prompt):
        self.asked.append((question, images[0].shape, system_prompt))
        return question

    def generate(self, question, do_sample, max_length):
        assert not do_sample
        # The real one counts its words with it.
        comfy.utils.ProgressBar(max_length).update(1)
        self.answer = self.medium if question == wording.MEDIUM else self.answers.pop(0)
        if callable(self.answer):
            self.answer = self.answer()
            comfy.utils.ProgressBar(max_length).update(1)
        return self.answer.split()

    def decode(self, words):
        return " ".join(words)


class Descriptions(Folder):
    def setUp(self):
        super().setUp()
        self.files = [self.picture(f"{i}.png", (1600, 800)) for i in range(4)]
        self.folder = self.library / "trainings/3/run-8"

    def run_node(self, clip, subject="character"):
        entries = [{"file": file, "text": "what was there before"} for file in self.files]
        return describe.LocalpipeDescribePictures.execute(
            clip=clip, pictures=json.dumps(entries), library=str(self.library), folder=str(self.folder),
            subject=subject)

    def texts(self):
        return json.loads((self.folder / "texts.json").read_text(encoding="utf-8"))

    def test_every_picture_gets_a_text(self):
        clip = VisionModel("A man, full body", '"a man in a café"', "a man", "a man")
        self.run_node(clip)
        self.assertEqual(self.texts(), [
            {"file": file, "text": text} for file, text in
            zip(self.files, ("a man, full body", "a man in a café", "a man", "a man"), strict=True)])
        self.assertEqual(os.listdir(self.folder), ["texts.json"])
        self.assertEqual(clip.asked[0], (wording.QUESTIONS["character"], (1, 544, 1088, 3), wording.RULES))
        self.assertEqual(clip.asked[1], (wording.MEDIUM, (1, 368, 720, 3), ""))

    def test_the_question_depends_on_the_subject(self):
        for subject in ("character", "object", "style"):
            clip = VisionModel(*["a thing"] * 4)
            self.run_node(clip, subject)
            # A style must not hear its own name.
            medium = set() if subject == "style" else {wording.MEDIUM}
            self.assertEqual({asked[0] for asked in clip.asked}, {wording.QUESTIONS[subject]} | medium)

    def test_the_medium_comes_last_unless_it_is_a_photo(self):
        for medium, subject, expected in (
                ("Anime drawing.", "character", "a man, front view, anime drawing"),
                ("3D render", "object", "a man, front view, 3d render"),
                ("3D render", "style", "a man, front view."),
                ("Photo", "character", "a man, front view."),
                ("", "character", "a man, front view.")):
            with self.subTest(medium=medium, subject=subject):
                self.run_node(VisionModel(*["a man, front view."] * 4, medium=medium), subject)
                self.assertEqual({entry["text"] for entry in self.texts()}, {expected})

    def test_what_counts_as_a_medium(self):
        for answer, expected in {
            "photo": "", "A photograph.": "", "realistic digital photo": "", "real-life image": "",
            "3D render": "3d render", "photorealistic render": "photorealistic render",
            "an oil painting": "oil painting", '"Pencil sketch"': "pencil sketch",
            "This is a drawing made with a soft pencil on paper.": "", "": "", "?!": "",
        }.items():
            with self.subTest(answer=answer):
                self.assertEqual(wording.medium(answer), expected)
        self.assertEqual(wording.with_medium("a cat, front view.", "cartoon"), "a cat, front view, cartoon")
        self.assertEqual(wording.with_medium("a cat, Pencil Sketch", "pencil sketch"), "a cat, Pencil Sketch")

    def test_the_others_go_on_after_a_failure(self):
        def broken():
            raise RuntimeError("mat1 and mat2")

        (self.library / self.files[0]).unlink()
        seen = []

        def look():
            seen.append(self.texts())
            return "a dog"

        with self.assertLogs(level="WARNING") as log:
            self.run_node(VisionModel("a cat", broken, look))
        self.assertEqual(seen, [[{"file": self.files[1], "text": "a cat"}]])
        self.assertEqual([entry["file"] for entry in self.texts()], [self.files[1], self.files[3]])
        self.assertEqual(len(log.output), 2)
        self.assertIn("inputs/0.png", log.output[0])

    def test_an_empty_answer_is_none(self):
        with self.assertLogs(level="WARNING"):
            self.run_node(VisionModel("a cat", "<think>hm", "  ", "a dog"))
        self.assertEqual([entry["file"] for entry in self.texts()], [self.files[0], self.files[3]])

    def test_without_any_text_it_fails(self):
        with self.assertLogs(level="WARNING"), self.assertRaisesRegex(shared.Problem, "None of the pictures"):
            self.run_node(VisionModel("", "", "", ""))
        self.assertFalse((self.folder / "texts.json").exists())

    def test_too_little_memory_ends_it(self):
        def full():
            raise torch.cuda.OutOfMemoryError("HIP out of memory")

        with self.assertRaises(torch.cuda.OutOfMemoryError):
            self.run_node(VisionModel("a cat", full))
        self.assertEqual(len(self.texts()), 1)

    def test_it_can_be_stopped_during_an_answer(self):
        def stop():
            comfy.model_management.interrupt_current_processing()
            return "a dog"

        shown = self.progress()
        with self.assertRaises(Interrupted):
            self.run_node(VisionModel("a cat", stop))
        self.assertEqual(self.texts(), [{"file": self.files[0], "text": "a cat"}])
        self.assertEqual(shown, [(0, 4), (1, 4)])

    def test_the_bar_counts_pictures_only(self):
        shown = self.progress()
        self.run_node(VisionModel(*["a cat"] * 4))
        self.assertEqual(shown, [(number, 4) for number in range(5)])

    def test_patches_are_the_same_as_with_the_convolution(self):
        model = torch.nn.Sequential(comfy.ops.manual_cast.Conv3d(3, 12, (2, 16, 16), (2, 16, 16)))
        torch.nn.init.normal_(model[0].weight)
        torch.nn.init.normal_(model[0].bias)
        patches = torch.randn(40, 3, 2, 16, 16)
        slow = model(patches).view(-1, 12)
        with describe.quick_patches(model), \
                mock.patch("torch.nn.functional.conv3d", side_effect=AssertionError):
            quick = model(patches).view(-1, 12)
        torch.testing.assert_close(quick, slow, atol=1e-4, rtol=1e-4)
        self.assertTrue(torch.equal(model(patches).view(-1, 12), slow))

    def test_answers_are_cleaned(self):
        for answer, expected in {
            "a man, front view": "a man, front view",
            "  A man stands.\n\nHe waves. ": "a man stands. He waves.",
            '"A man, front view."': "a man, front view.",
            "“A man, front view”": "a man, front view",
            'a sign that says "OPEN"': 'a sign that says "OPEN"',
            "Caption: a man, front view": "a man, front view",
            "**Caption:** a *red* chair": "a red chair",
            "Sure! Here is the caption: \"A dog on a lawn.\"": "a dog on a lawn.",
            "The image shows a man in a hat.": "a man in a hat.",
            "This is a 3D render of a man.": "a man.",
            "A digital illustration of a house by a lake": "a house by a lake",
            "In this picture, there is a house": "a house",
            "- a man\n- front view\n- grey background": "a man, front view, grey background",
            "1. a man\n2. front view": "a man, front view",
            "a man. There is no background.": "a man.",
            "a man in a room with no windows, front view": "a man in a room, front view",
            "a sign that says no parking": "a sign that says no parking",
            "a teapot on a table, soft light, watercolor style": "a teapot on a table, soft light",
            "a man, in an anime style, green sweater, 3D render.": "a man, green sweater.",
            "A pencil sketch of a chair": "a chair",
            "a chair, beside an oil painting, soft light": "a chair, beside an oil painting, soft light",
            "a man in 1920s style, side view": "a man in 1920s style, side view",
            "T-shirt on a chair": "T-shirt on a chair",
            "<think>\nA man? Yes.\n</think>\n\na man": "a man",
            "<think>I wonder": "",
            "a man, no visible face, grey background, no other objects.": "a man, grey background.",
            "a man, side view, arms not visible, brown jacket": "a man, side view, brown jacket",
            "a knot on a snowy north wall, nobody": "a knot on a snowy north wall, nobody",
            "...": "",
        }.items():
            with self.subTest(answer=answer):
                self.assertEqual(wording.clean(answer), expected)

    def test_an_answer_that_was_cut_off_ends_where_it_makes_sense(self):
        for answer, expected in {
            "a man on a road. He wears a 2.5 m long sca": "a man on a road.",
            "a man, front view, grey backgr": "a man, front view",
            "a man in a": "a man in a",
        }.items():
            with self.subTest(answer=answer):
                self.assertEqual(wording.clean(answer, cut=True), expected)
        long = " ".join(["a man stands."] * 30 + ["He"] * 90)
        self.run_node(VisionModel(*[long] * 4))
        self.assertTrue(self.texts()[0]["text"].endswith("stands."))


class Contract(unittest.TestCase):
    """The nodes, the templates and the app must agree on names, types and limits."""

    RUST = (ROOT / "crates/core/src/training.rs").read_text(encoding="utf-8")
    # Set by the engine and not by the app.
    BY_ENGINE = {"library", "folder"}

    def check(self, name, node, function, optional=()):
        template = json.loads((ROOT / f"workflows/{name}.json").read_text(encoding="utf-8"))
        schema = {field.id: field for field in node.define_schema().inputs}
        [(key, used)] = [(key, used) for key, used in template["graph"].items()
                         if used["class_type"] == node.define_schema().node_id]
        self.assertEqual(set(used["inputs"]), set(schema))
        self.assertEqual(list(template["outputs"].values()), [key])
        for param, (target, field) in template["params"].items():
            self.assertIn(field, template["graph"][target]["inputs"], param)
        body = re.search(rf"pub fn {function}\(.*?\n    \}}\n", self.RUST, re.DOTALL)[0]
        sent = set(re.findall(r'\(\s*"(\w+)",\s*(?:ParamValue|number)', body))
        self.assertEqual(sent | self.BY_ENGINE | set(optional), set(template["params"]))
        models = re.search(rf"{function.upper()}_MODELS: \[&str; \d\] = \[(.*?)\]", self.RUST)[1]
        self.assertEqual(re.findall(r'"(.+?)"', models), template["models"])
        return used["inputs"], schema

    def constant(self, pattern):
        return [float(number.replace("_", "")) for number in re.search(pattern, self.RUST).groups()]

    def test_training(self):
        inputs, schema = self.check("train_lora", train.LocalpipeTrainLora, "train", ["unet"])
        for name, value in inputs.items():
            default = getattr(schema[name], "default", None)
            if default is not None:
                # The engine fills in a number only if the template has one of the same type.
                self.assertEqual((value, type(value)), (default, type(default)), name)
        steps = self.constant(r"STEPS: .* = (\d+)\.\.=(\d+);")
        ranks = self.constant(r"RANKS: .* = \[(\d+), .*, (\d+)\];")
        sizes = self.constant(r"SIZES: .* = \[(\d+), .*, (\d+)\];")
        rates = self.constant(r"rate\.clamp\(([\de.-]+), ([\de.-]+)\)")
        limits = {"steps": steps, "rank": ranks, "size": sizes, "learning_rate": rates,
                  "seed": (0, 2**32 - 1), "save_every": (1, steps[1])}
        for name, (least, most) in limits.items():
            self.assertLessEqual(schema[name].min, least, name)
            self.assertGreaterEqual(schema[name].max, most, name)
        normal = re.search(r"NORMAL: Self = Self \{(.*?)\}", self.RUST)[1]
        for name in ("size", "steps", "rank", "learning_rate"):
            self.assertEqual(inputs[name], float(re.search(rf"{name}: ([\de.-]+)", normal)[1]), name)

    def test_describing(self):
        inputs, schema = self.check("describe_pictures", describe.LocalpipeDescribePictures, "describe")
        subjects = re.findall(r'Self::\w+ => "(\w+)",', self.RUST)
        self.assertEqual(schema["subject"].options, subjects)
        self.assertIn(inputs["subject"], subjects)
        self.assertIn(f'"{describe.TEXTS}"', self.RUST)

    def test_stages(self):
        self.assertIn('format!("step_{:05}.safetensors", self.step)', self.RUST)
        self.assertEqual(train.stage_name(600), "step_00600.safetensors")


if __name__ == "__main__":
    unittest.main()
