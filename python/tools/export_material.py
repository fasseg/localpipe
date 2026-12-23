"""Writes a finished material in the form that a game engine expects.

Usage: python -I export_material.py REQUEST.json, with the outputs and the size of a `FINISH` job (see
`crates/core/src/material.rs`), `name`, `profile` and `output`.
"""
import math
import sys
from pathlib import Path

# `python -I` leaves this folder out of the search path. At the end, it cannot hide other modules.
sys.path.append(str(Path(__file__).resolve().parent))

import protocol  # before everything that loads Blender
from protocol import ToolError

import bpy
import numpy as np

import blender
import engines
import png
import relief

PREVIEW = 256  # pixels, what Blender itself uses


def export(request):
    profile = {"godot": _godot, "unity": _unity, "unreal": _unreal, "blender": _blender}[request["profile"]]
    size = request["size"]
    if not math.isfinite(size) or size <= 0:
        raise ToolError("The size of the material must be more than 0 metres.", f"size: {size}")
    progress = protocol.Progress(["Open the material", "Write the files"])
    progress.next()
    bpy.ops.wm.read_factory_settings(use_empty=True)
    height, normal = (blender.pixels(blender.open_picture(request[name])) for name in ("height", "normal"))
    depth = relief.depth(height[..., 0], normal, size)
    progress.next()
    folder = Path(request["output"])
    profile(folder, request["name"], request, size, depth)
    return sorted(path.name for path in folder.iterdir())


def _pictures(files):
    roles = {blender.BASE_COLOUR: "base_color", blender.NORMAL: "normal", blender.ORM: "orm"}
    return {role: blender.open_picture(files[name]) for role, name in roles.items()}


def _godot(folder, name, files, size, depth):
    """Two materials that share their pictures. The paths in them are relative, so that the folder
    works anywhere in a project."""
    for picture in ("base_color", "normal", "orm", "height"):
        png.copy(files[picture], folder / f"{name}_{picture}.png")
    # Godot measures the depth in hundredths of a repeat. Switched off, because it costs time.
    parallax = ['heightmap_texture = ExtResource("height")', f"heightmap_scale = {depth / size * 100:.4f}"]
    # By position in the world instead of texture coordinates. Knows no parallax.
    repeats = 1 / size
    world = ["uv1_triplanar = true", "uv1_world_triplanar = true",
             f"uv1_scale = Vector3({repeats:.6f}, {repeats:.6f}, {repeats:.6f})"]
    (folder / f"{name}.tres").write_text(_godot_material(name, ["base_color", "normal", "orm", "height"], parallax))
    (folder / f"{name}_world.tres").write_text(_godot_material(name, ["base_color", "normal", "orm"], world))
    engines.write_readme(
        folder,
        "Copy this folder into your Godot project. Then drag a material onto an object:",
        f"{name}_world.tres is for level blocks. It always has the real size ({size:g} m) and needs no texture",
        "coordinates.",
        f"{name}.tres is for models with texture coordinates. For deeper gaps, switch on Height > Enabled in it.",
    )


def _godot_material(name, pictures, settings):
    return "\n".join([
        '[gd_resource type="ORMMaterial3D" format=3]',
        "",
        *(f'[ext_resource type="Texture2D" path="{name}_{picture}.png" id="{picture}"]' for picture in pictures),
        "",
        "[resource]",
        f'resource_name = "{name}"',
        'albedo_texture = ExtResource("base_color")',
        'orm_texture = ExtResource("orm")',
        "normal_enabled = true",
        'normal_texture = ExtResource("normal")',
        "ao_enabled = true",
        *settings,
        "",
    ])


def _unity(folder, name, files, size, depth):
    engines.unity_pictures(folder, name, _pictures(files))
    png.copy(files["height"], folder / f"{name}_Height.png")
    engines.write_readme(
        folder,
        f"Copy this folder into Assets. Click {name}_Normal and set Texture Type to Normal map.",
        f"Click {name}_MaskMap and {name}_Height and switch off sRGB.",
        "Create a material (URP or HDRP Lit). Put the BaseMap, the Normal and the Height into the slots with",
        "these names, and the MaskMap into Mask Map, or in URP into Metallic Map and Occlusion Map. Smoothness: 1.",
        f"The texture covers {size:g} m, so on a wall of {4 * size:g} m set Tiling to 4.",
        f"Height: {depth / size:.3f} in URP. In HDRP choose Amplitude, {depth * 100:.1f} cm.",
    )


def _unreal(folder, name, files, size, depth):
    engines.unreal_pictures(folder, name, _pictures(files))
    png.copy(files["height"], folder / f"T_{name}_H.png")
    engines.write_readme(
        folder,
        f"Drag the pictures into the Content Browser. Open T_{name}_ORM and T_{name}_H and switch off sRGB,",
        "and choose Masks as compression for the first one.",
        f"Create a material M_{name}: BC goes to Base Color, N to Normal, and of ORM red to Ambient Occlusion,",
        "green to Roughness and blue to Metallic.",
        f"The texture covers {size:g} m. For level blocks use WorldAlignedTexture with a size of {size * 100:g}.",
        f"H is the height for Nanite displacement: {depth * 100:.1f} cm between black and white.",
    )


def _blender(folder, name, files, size, depth):
    """A file with the material for the asset browser, on a ball of the right size."""
    material = blender.make_material(name, files["base_color"], files["normal"], files["orm"])
    nodes, links = material.node_tree.nodes, material.node_tree.links
    height = nodes.new("ShaderNodeTexImage")
    height.image = blender.packed_picture(files["height"], f"{name}_height")
    height.location = (-350, -600)
    displacement = nodes.new("ShaderNodeDisplacement")
    displacement.inputs["Scale"].default_value = depth
    displacement.location = (50, -400)
    links.new(height.outputs["Color"], displacement.inputs["Height"])
    output = next(node for node in nodes if node.type == "OUTPUT_MATERIAL")
    links.new(displacement.outputs["Displacement"], output.inputs["Displacement"])
    # Really moves the surface where it has enough vertices. As bumps, everything that the normal map
    # already shows would count twice.
    material.displacement_method = "DISPLACEMENT"

    ball = _ball(size, material)
    material.asset_mark()
    material.asset_data.description = f"The texture covers {size:g} m."
    _add_preview(material, ball)
    for image in list(bpy.data.images):
        if not image.packed_file:  # loaded to measure the depth
            bpy.data.images.remove(image)
    bpy.ops.wm.save_as_mainfile(filepath=str(folder / f"{name}.blend"), copy=True)
    engines.write_readme(
        folder,
        f"Open {name}.blend, or put it into a folder of your asset library to find {name} in the Asset Browser.",
        f"The texture covers {size:g} m. Scale the texture coordinates of your model to fit.",
        "To see real depth in Cycles, give your model more vertices with a Subdivision Surface modifier (Simple).",
    )


def _ball(size, material):
    """The texture goes around it four times, in its real size."""
    bpy.ops.mesh.primitive_uv_sphere_add(segments=64, ring_count=32, radius=4 * size / math.tau)
    ball = bpy.context.object
    ball.name = ball.data.name = "Ball"
    ball.data.shade_smooth()
    places = np.array([place.uv for place in ball.data.uv_layers.active.data]) * [4, 2]
    ball.data.uv_layers.active.data.foreach_set("uv", places.ravel())
    ball.data.materials.append(material)
    return ball


def _add_preview(material, ball):
    """Blender makes previews only in its window, so this takes a photo of the ball."""
    scene = bpy.context.scene
    distance = ball.dimensions.x * 3
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    camera.location = (0, -distance, 0)
    camera.rotation_euler = (math.pi / 2, 0, 0)
    camera.data.angle = 0.36
    light = bpy.data.objects.new("Light", bpy.data.lights.new("Light", "SUN"))
    light.rotation_euler = (0.9, 0, -0.6)
    light.data.energy = 4
    for thing in (camera, light):
        scene.collection.objects.link(thing)
    scene.camera = camera
    scene.world = bpy.data.worlds.new("World")
    scene.world.use_nodes = True
    scene.world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.5, 0.5, 0.5, 1)
    scene.render.engine = "CYCLES"
    scene.cycles.samples = 32
    scene.view_settings.view_transform = "Standard"
    scene.render.film_transparent = True
    scene.render.resolution_x = scene.render.resolution_y = PREVIEW
    photo = Path(bpy.app.tempdir) / "preview.png"
    scene.render.filepath = str(photo)
    bpy.ops.render.render(write_still=True)
    scene.render.filepath = "//"

    image = bpy.data.images.load(str(photo))
    preview = material.preview_ensure()
    preview.image_size = image.size
    preview.image_pixels_float.foreach_set(blender.pixels(image).ravel())
    bpy.data.images.remove(image)
    photo.unlink()


if __name__ == "__main__":
    protocol.run(export, "The material could not be exported. Finish it again and repeat the export.")
