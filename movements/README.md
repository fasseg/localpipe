# Movements

Movements that every character with our 23 bones can play: walking, running, jumping, sitting,
fighting, working and more. `movements.toml` lists them, `movements.glb` holds them.

## Origin and licence

The animations are by **Quaternius**, <https://quaternius.com>, from the *Universal Animation Library*
and the *Universal Animation Library 2* (Standard editions). They are released under
[CC0 1.0 Universal](https://creativecommons.org/publicdomain/zero/1.0/), which gives them to the public
domain: you may use, change and sell them without asking and without naming anybody. The full text is in
[LICENSE](LICENSE). It holds for this folder only, not for the rest of localpipe.

What we changed: other bone names and axes, no fingers, exactly straight arms in the T-pose, 30 frames
per second. Movements that only make sense with something in the hands are left out.

## What the numbers mean

- The space is that of our characters: Y up, the front towards +Z, the left side at +X. In the T-pose
  every bone has the rotation zero. So the turn of a bone in the space of the character,
  parent times child from the root down, is how far it is turned away from the T-pose. For a skeleton
  with other axes, multiply that by the turn of its own bone in the T-pose.
- A bone without a channel stays as it is in the T-pose, seen from its parent.
- One unit is the height of the hips above the ground. Multiply the position of the hips with that height.
- All movements stay in place. In the jumps the hips hardly rise either: the game lifts the character.
- The packs have the surface of the water at the height 0. Here, swimmers are lifted to the height
  of the hips.

## Build it again

Get `UAL1_Standard.fbx` and `UAL2_Standard.fbx` from Quaternius, or from
<https://github.com/IAFahim/humanoid-clips> (`com.humanoid.clips/Models`, commit `c7623d3`), then:

    runtime/venv-tools/bin/python -I scripts/make_movements.py UAL1_Standard.fbx UAL2_Standard.fbx
    runtime/venv-tools/bin/python -m pytest python/tests/test_movements.py

To add a movement, add a block to `movements.toml` first; `source` is the name of the pack and of the clip.
The script says so if `loops` or `seconds` are wrong. The same files always give the same bytes.
