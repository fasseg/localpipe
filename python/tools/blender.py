"""Reading and writing models with Blender. Blender's space is used throughout: metres, Z points up
and the front looks towards -Y. The glTF files have Y up and the front towards +Z."""
from pathlib import Path

import bpy
import numpy as np

import png
from protocol import ToolError

# Texture roles, by the input of Blender's standard material that they feed.
BASE_COLOUR = "Base Color"
ORM = "Roughness"  # occlusion, roughness and metallic share one picture
NORMAL = "Normal"


def open_model(path, merge_vertices=False):
    """Starts an empty scene with the GLB and returns its meshes."""
    bpy.ops.wm.read_factory_settings(use_empty=True)
    try:
        bpy.ops.import_scene.gltf(filepath=str(path), merge_vertices=merge_vertices)
    except RuntimeError as error:
        raise ToolError(
            "The 3D model could not be opened. Create it again and repeat this step.", str(error)
        ) from error
    meshes = [thing for thing in bpy.data.objects if thing.type == "MESH" and thing.data.polygons]
    if not meshes:
        raise ToolError("The 3D model is empty. Create it again and repeat this step.")
    return meshes


def save_glb(path):
    """Writes the whole scene. Custom properties stay out of the file, because the engine stores the
    complete prompt in them. Tangents too: every game engine computes the same ones on import."""
    bpy.ops.export_scene.gltf(
        filepath=str(path),
        export_format="GLB",
        export_extras=False,
        export_tangents=False,
        export_animations=False,
        export_skins=False,
        export_morph=False,
    )


def textures(material):
    """The pictures of a material by role."""
    shaders = [node for node in material.node_tree.nodes if node.type == "BSDF_PRINCIPLED"]
    if not shaders:
        return {}
    found = {role: _picture(shaders[0].inputs[role]) for role in (BASE_COLOUR, ORM, NORMAL)}
    return {role: picture for role, picture in found.items() if picture}


def open_picture(path):
    """Loads a picture to read its numbers."""
    try:
        picture = bpy.data.images.load(str(path), check_existing=True)
    except RuntimeError as error:
        raise ToolError("A picture of this material is missing. Make the material again.", str(error)) from error
    if not picture.has_data and not picture.size[0]:
        raise ToolError("A picture of this material is damaged. Make its maps again.", str(path))
    picture.colorspace_settings.name = "Non-Color"
    return picture


def make_material(name, base_colour, normal, orm):
    """A material in the form that the exporter for GLB understands."""
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    material.use_backface_culling = True
    nodes, links = material.node_tree.nodes, material.node_tree.links
    shader = next(node for node in nodes if node.type == "BSDF_PRINCIPLED")
    colour = _picture_node(nodes, base_colour, f"{name}_color", (-700, 300), colour=True)
    links.new(colour.outputs["Color"], shader.inputs[BASE_COLOUR])

    channels = nodes.new("ShaderNodeSeparateColor")
    channels.location = (-350, 0)
    links.new(_picture_node(nodes, orm, f"{name}_orm", (-700, 0)).outputs["Color"], channels.inputs["Color"])
    links.new(channels.outputs["Green"], shader.inputs["Roughness"])
    links.new(channels.outputs["Blue"], shader.inputs["Metallic"])
    # Blender itself has no use for occlusion. The exporter looks for a group with this name.
    extra = nodes.new("ShaderNodeGroup")
    extra.node_tree = _occlusion_group()
    extra.location = (50, 500)
    links.new(channels.outputs["Red"], extra.inputs["Occlusion"])

    direction = nodes.new("ShaderNodeNormalMap")
    direction.location = (-350, -300)
    links.new(_picture_node(nodes, normal, f"{name}_normal", (-700, -300)).outputs["Color"], direction.inputs["Color"])
    links.new(direction.outputs["Normal"], shader.inputs[NORMAL])
    return material


def _picture_node(nodes, path, name, place, colour=False):
    node = nodes.new("ShaderNodeTexImage")
    node.image = packed_picture(path, name, colour)
    node.location = place
    return node


def packed_picture(path, name, colour=False):
    """A picture that never was a file, as far as Blender knows. Otherwise it would write the name of
    that file, or even the user's folders, into everything it saves."""
    content = Path(path).read_bytes()
    picture = bpy.data.images.new(name, 1, 1)
    picture.pack(data=content, data_len=len(content))
    picture.source = "FILE"
    picture.colorspace_settings.name = "sRGB" if colour else "Non-Color"
    return picture


def _occlusion_group():
    name = "glTF Material Output"
    if name not in bpy.data.node_groups:
        group = bpy.data.node_groups.new(name, "ShaderNodeTree")
        group.interface.new_socket("Occlusion", in_out="INPUT", socket_type="NodeSocketFloat")
    return bpy.data.node_groups[name]


def _picture(socket):
    """Follows the links from an input back to the first picture."""
    while socket.links:
        node = socket.links[0].from_node
        if node.type == "TEX_IMAGE":
            return node.image
        # Both nodes that sit in between (split channels, normal map) name their picture input so.
        socket = node.inputs["Color"]
    return None


def pixels(image):
    """Rows from bottom to top, values 0 to 1."""
    width, height = image.size
    values = np.empty(width * height * image.channels, np.float32)
    image.pixels.foreach_get(values)
    return values.reshape(height, width, image.channels)


def green_flipped(image):
    """The pixels of a normal map for the other direction of green."""
    values = pixels(image)[..., :3]
    values[..., 1] = 1 - values[..., 1]
    return values


def save_pixels(values, path):
    """Writes a PNG with exactly these values, three or four per pixel."""
    png.write(path, np.rint(values[::-1].clip(0, 1) * 255).astype(np.uint8))


def flip_green(material):
    """Replaces the normal map of a material by one with the other direction of green."""
    old = textures(material)[NORMAL]
    path = Path(bpy.app.tempdir) / "normal.png"
    save_pixels(green_flipped(old), path)
    new = bpy.data.images.load(str(path))
    new.colorspace_settings.name = "Non-Color"
    new.pack()
    new.filepath_raw = ""  # otherwise the exporter takes the name from there
    path.unlink()
    for node in material.node_tree.nodes:
        if node.type == "TEX_IMAGE" and node.image == old:
            node.image = new
    bpy.data.images.remove(old)
