# localpipe

Generates images and 3D game assets on the local AMD graphics card. Rust and iced for the
app, ComfyUI as a hidden engine that the app starts and stops. When the app is started from this
folder, everything stays in it.

![The Create page: prompt, size and seed on the left, the picture and earlier results on the right](docs/screenshots/create.png)

The screenshots on this page show the interface with simple stand-in pictures and models, not what the
image and 3D models make.

    cargo run --release -p localpipe            # start the app
    cargo run --release -p localpipe -- --demo  # try the UI with a simulated engine

## Graphics cards

The setup finds the AMD cards in this computer and installs what they need. Only the RX 7800 XT has
been tested. The others are those that the installed PyTorch supports.

| Type | Cards, for example |
|---|---|
| `gfx1200`, `gfx1201` | RX 9060 XT, RX 9070, RX 9070 XT |
| `gfx1100`, `gfx1101`, `gfx1102` | RX 7900 XTX, RX 7800 XT, RX 7700 XT, RX 7600 |
| `gfx1030` | RX 6800, RX 6800 XT, RX 6900 XT, RX 6950 XT |
| `gfx1103`, `gfx1150`, `gfx1151` | Graphics units in processors, such as Radeon 780M, 890M, 8060S |
| `gfx908`, `gfx90a`, `gfx942`, `gfx950` | Instinct accelerators |

Smaller RX 6000 cards, RX 5000 and older ones, NVIDIA and Intel do not work. `scripts/gpu-types.sh`
shows what the setup finds. The models were chosen for 16 GB of graphics memory; with less, large
jobs can run out of it.

After changing the card, close the app, delete `runtime/engine-installed` in the data folder and start
the app again. The setup then downloads only what is missing.

## Install on Arch Linux

    cd packaging/arch
    makepkg -Cfi       # -i installs the package with pacman, which asks for your password

The installed app keeps the engine, models and library in `~/.local/share/localpipe`. Set
`LOCALPIPE_DATA` to the complete path of another folder if you want them elsewhere. To go on with the data of this
project folder instead of downloading everything again, link it before the first start:

    ln -s <this folder> ~/.local/share/localpipe

Uninstalling the package leaves your data where it is.

## Folders

| Folder | Content |
|---|---|
| `crates/core` | Jobs, settings, model catalogue, database, command/event interface |
| `crates/engine` | Engine process, queue, downloads, setup, LoRA library, Civitai search, 3D tools |
| `crates/viewport` | 3D viewer |
| `crates/app` | User interface |
| `packaging` | Package for Arch Linux |
| `movements` | What characters can do. In the public domain (CC0). |
| `python/tools` | Makes 3D models, characters, materials and building pieces ready for games and exports them, mostly with Blender's Python module |
| `python/nodes` | Our own steps for the engine: train a LoRA, describe pictures |
| `workflows`, `catalog.toml`, `presets.toml` | Engine graphs, downloadable models, prompt presets |
| `library` | Your images, trainings and the job database. Back this up. |
| `runtime`, `models` | Engine, caches and model files. Can be downloaded again, except LoRAs that you made yourself: they are in `models/loras`. |
| `runtime/keys.json` | Your Hugging Face and Civitai keys. Only you can read it. Do not share it. |
| `runtime/agents.key` | The key for agents on other computers. Only you can read it. |

## Images

Times are for 1024 x 1024 on an RX 7800 XT, after the first picture.

| Task | Model | Time |
|---|---|---|
| From words | Z-Image-Turbo | 11 s |
| From words | FLUX.3 Klein / SDXL | 15 s |
| Change, repaint, pose, depth, outline | Z-Image-Turbo | 10 to 15 s |
| Edit with words, 1 picture / 2 pictures | FLUX.3 Klein | 32 s / 55 s |
| Edit with words, 1 picture / 2 pictures | Qwen-Image-2.1 | 75 s / 132 s |
| Upscale to 2048 x 2048 | Z-Image-Turbo, Real-ESRGAN | 43 s |

A LoRA only works with the model family it was made for. The LoRAs page finds them on Civitai and
other sites with the same interface; many newer files there need a free API key (Settings).

What stays from one picture to the next, such as a preset, a LoRA, a starting picture or a fixed seed,
is listed above the Generate button. "Clear" switches it off.

## Your own LoRA

A LoRA teaches Z-Image-Turbo a character, an object or a style from your own pictures. On the page
LoRAs, open "Make your own":

1. **Pictures**: 10 to 30 are good, at least 5 are needed. Different views, places and light help more
   than many similar pictures. Text files with the same names become the descriptions.
2. **Descriptions**: choose a made-up word that will switch the LoRA on, and let Qwen3-VL write what is on
   each picture. Correct what is wrong. Leave out what should always be the same, such as the face, or
   clothes that belong to the character.
3. **Training**: it takes the whole graphics card, so other pictures wait. Pause it at any time. After
   a pause, a crash or closing the app it goes on from the last saved step.
4. **Compare and keep**: the app makes the same test pictures with every saved version and without the LoRA. Keep
   the best one. Later versions are not always better: they can copy your pictures too closely.

| Training | Pictures | Steps | Time on an RX 7800 XT |
|---|---|---|---|
| Normal | 512 x 512 | 600 | 13 min |
| Thorough, finer detail | 768 x 768 | 900 | 43 min |

It needs 16 GB of graphics memory and two more models: Z-Image (6.2 GB) and, for the descriptions,
Qwen3-VL (9.4 GB, shared with Qwen-Image-2.1). Use only pictures that you may use, and ask people before
you train their face.

## 3D models

The 3D page leads from words or a picture to files for a game engine. Every step can be repeated.

![The 3D page: size, triangles, levels of detail and collision of a finished model](docs/screenshots/3d.png)

| Step | Time |
|---|---|
| Cut-out (background removed) | 2 s |
| Draft: right shape, colours too pale | 25 to 40 s |
| Standard: 50 000 triangles, 2K textures | 1 to 5 min |
| Fine: 100 000 triangles, 4K textures | 3 to 25 min |
| Other triangle count or texture, right after making the model | 5 to 20 s |
| Ready for games: size, pivot, levels of detail, collision | 5 s |
| Skeleton, only for characters | 2 s |
| Export | 1 s |

Bulky objects take longest.

"Made by" in step 3 chooses the model. Both can be tried on the same cut-out.

| Model | Good for |
|---|---|
| TRELLIS.2 (default) | Characters, faces, buildings |
| Pixal3D | Writing, small parts, machines. Often faster. Buildings can get holes. |

Pixal3D needs TRELLIS.2 as well (Models page). It sees the object from where the picture was taken,
so a picture from above gives a model that leans. The app straightens it if it has a clear base or is
thin like a bicycle. For all others there is "Tilt" in step 4. It is set up for pictures like those
made here, which look as if taken from far away. Boxy things in photos from close by come out skewed;
use TRELLIS.2 for them.

| Export | Content |
|---|---|
| Godot | GLB with collision. Godot makes the levels of detail itself. |
| Unity | FBX with LOD group, collision FBX, textures, `README.txt` with the remaining steps |
| Unreal Engine | FBX with LOD group and `UCX_` collision, textures, `README.txt` |
| Blender | GLB with all levels and collision shapes |

The Godot exports of models, materials and building pieces were tested in Godot 4.8. The Unity and
Unreal exports follow the documentation of these engines but were not opened in them.

## Characters

Choose "Character" in the first step. The picture then shows the whole body with the arms held away,
which matters more for a good skeleton than anything else. The step Skeleton finds 18 joints by
itself. Drag the rings that are not in the middle of a joint, from the front and from the side; hold
Ctrl to move one freely. Then try the poses and movements below the character.

![The step Skeleton: a character runs](docs/screenshots/character.png)

| "How it bends" | For |
|---|---|
| Stiff | Armour and robots |
| Normal | Most people |
| Soft | Wide clothes, big bellies |

The skeleton has 23 bones with the names that Godot and Unity use for people, so animations made for
other characters fit. It has no fingers and no face.

### Movements

Every character can play 54 movements: standing, walking, jumping, sitting, fighting, working and
others. Click one below the character to watch it, and switch on "Export this movement" to take it
along. The step Export lists your choice. A new installation begins with idle, walk and run.

The movements stay in place, so your game moves the character, also upwards in a jump. They are
fitted to the size of each character. Hands have no fingers and do not hold anything.

They come from the Universal Animation Library by [Quaternius](https://quaternius.com) and are in the
public domain (CC0), so you may use them in any game. See [movements/README.md](movements/README.md).

| Export | Content |
|---|---|
| Godot | GLB with the movements, and import settings that tell Godot which bone is which |
| Unity | FBX for "Humanoid" with the movements, textures, `README.txt` |
| Unreal Engine | FBX with the bone names of the mannequin, one more FBX for each movement, textures, `README.txt` |
| Blender | GLB with the movements and bones named `.L` and `.R` |

A long robe or a cape follows the legs and stretches in a high kick. Hands that touch the body stick
to it; make such a character again with its arms further away. The Godot export was tested in Godot
4.8, the FBX files only with Godot's own reader.

## Materials and building pieces

The Materials page makes textures that repeat without a visible edge, and everything that a game
needs to light them.

![The Materials page: real width, relief, gloss and metal of a brick material, shown on a ball](docs/screenshots/materials.png)

| Step | Time |
|---|---|
| Texture from words, 1024 x 1024 | 13 s |
| Texture from a photo: straightened, without shadows | 40 s |
| Photo that is flat already: only its edges are repaired | 14 s |
| Maps (colour without shadows, relief, height, roughness, gaps), 1K / 2K | 30 s / 3 min |
| Finish: real size, relief, gloss, metal | 1 s |
| Building pieces | 1 to 3 s |

The maps need the model Comfy Tatami (30 GB, Models page). It cannot tell metal from other surfaces,
so choose that in the step Finish. In all files of this app green points up in the relief map
(OpenGL); only the Unreal export turns it round.

Building pieces are walls, openings, posts, floors, stairs and ramps, all as wide as one step of a
grid and covered with your materials at their real size. On the 3D page "Fit to a grid" does the same
for generated models.

| Export | Material | Building pieces |
|---|---|---|
| Godot | Pictures, `.tres` for models and `_world.tres` for blocks without texture coordinates | One GLB with collision, for a MeshLibrary |
| Unity | Base map, normal map, mask map, height map | One FBX per piece, textures |
| Unreal Engine | `_BC`, `_N`, `_ORM`, `_H` | One FBX per piece with `UCX_` collision, textures |
| Blender | `.blend` with the material as an asset | One GLB |

## Agents

Coding agents can make assets for the project they work on, through the Model Context Protocol (MCP).
For Claude Code, run this once and then start it in the folder of your game:

    claude mcp add --scope user localpipe -- localpipe mcp

Other agents need the command `localpipe mcp`, connected through standard input and output. Then ask
for what you need, for example "make an ammunition crate, 80 cm long, and put it into the level".

| Tools | What they do |
|---|---|
| `make_game_asset` | From words or a picture to finished files in the project, in one call |
| `make_pictures`, `edit_picture`, `enlarge_picture` | Pictures |
| `make_3d_model`, `prepare_model`, `add_skeleton` | Single steps, to compare or correct something |
| `make_material`, `make_building_pieces` | Materials and pieces for buildings |
| `look`, `list_results`, `overview` | See results from all sides, find earlier ones, see what is installed |
| `export_asset`, `wait`, `cancel` | Files for the engine, and work that takes longer |

- The app can be open or closed. If it is open, the jobs of agents appear in its queue. If it is
  closed, the first agent starts the engine, which ends ten minutes after the last job. If you open the
  app in the meantime, it takes over and goes on with the queue.
- All results are in the library, marked with the name of the agent.
- Agents read and write files only in the project folder. Add `--folder PATH` after `localpipe mcp` to
  choose other folders. They cannot delete results, change settings, download models or see your keys.
- "Agents" on the Settings page switches all of this off.

### Agents on other computers

Switch on "Let agents on other computers connect" on the Settings page and choose the folder that they
can use. The page then shows the command for Claude Code on the other computer; the button next to it
copies the command with the key. localpipe listens only while the app is open.

Without the app, for example on a computer without a screen, this does the same:

    localpipe mcp --listen 0.0.0.0:7420 --folder /path/to/the/project

`0.0.0.0` stands for all networks of the computer. Use one of its addresses instead to listen only
there. The port 7420 may have to be opened in the firewall.

- Everybody needs the key in `runtime/agents.key`. To lock all of them out, delete that file and switch
  the setting off and on again. localpipe then makes a new key.
- **The connection is not encrypted.** Whoever can read the traffic of the network can read the key,
  too. Use it only in a network that you trust, never on the open internet.
- Encrypted, and without a listener, it works through SSH. Run this on the other computer:

      claude mcp add --scope user localpipe -- ssh USER@HOST localpipe mcp --folder /path/to/the/project

- In both cases the files are written on the computer of localpipe. Share the folder of the project
  between the computers, or copy the files.

## Tests

    cargo test --workspace
    uv pip install --python runtime/venv-tools/bin/python pytest==9.2.0
    runtime/venv-tools/bin/python -m pytest python/tests
    runtime/venv-engine/bin/python -m unittest discover -s python/tests -p test_nodes.py

These need the GPU and a project folder with a temporary `library` (links to the rest are fine):

    LOCALPIPE_LIVE_ROOT=<folder> LOCALPIPE_SCREENS=<folder> LOCALPIPE_PHOTO=<picture> \
        cargo test -p localpipe -- --ignored live
    cargo run -p lp-engine --example gpu_check -- <folder> [run|kill|crash|download ID|model IMAGE|prepare GLB FOLDER|material FOLDER [2k]|training FOLDER TRIGGER [STEPS]|character NAME PROMPT]

## Licence

Copyright (C) 2026 fasseg

localpipe is free software: you can use, change and share it under the terms of the
[GNU General Public License](LICENSE), version 3 or any later version. It comes without any warranty.

This licence does not cover what you make with the app. You can use your pictures, models and
materials in any game, also in one that is sold or closed, if the licence of the model that made them
allows it.

The movements in `movements` are not under this licence. They are in the public domain (CC0).

The setup downloads the engine (ComfyUI, GPL-3.0) and Blender's Python module (GPL-3.0). The models
are not part of this project either and have licences of their own. This is what `catalog.toml` says
about them; read the licence on the model's page before you sell something.

| Model | Licence | Commercial use |
|---|---|---|
| Z-Image-Turbo | Apache-2.0 | Yes |
| Z-Image | Apache-2.0 | Yes |
| Qwen3-VL | Apache-2.0 | Yes |
| BiRefNet | MIT | Yes |
| TRELLIS.2 | MIT (DINOv3 encoder: DINOv3 License) | Yes |
| Pixal3D | MIT (DINOv3 encoder: DINOv3 License) | Yes |
| TRELLIS.2 (bf16) | MIT | Yes |
| Qwen-Image-2.1 Turbo | Qwen Research License | **No** |
| FLUX.3 Klein | FLUX Kommunity License | **Limited** |
| Z-Image Fun ControlNet Union 2.1 | Apache-2.0 | Yes |
| SDPose | MIT | Yes |
| Depth Anything 3 | Apache-2.0 | Yes |
| Real-ESRGAN x4plus | BSD-3-Clause | Yes |
| Stable Diffusion XL | CreativeML Open RAIL++-M | Yes |
| Comfy Tatami | Apache-2.0 | Yes |

LoRAs and checkpoints from Civitai and other sites have their own terms, too. The LoRAs page shows
whether pictures made with them may be sold, if that is known.
