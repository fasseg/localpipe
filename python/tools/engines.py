"""What the game engines expect of names, axes and pictures. Used by all exports."""
from contextlib import contextmanager
from pathlib import Path

import bpy
import numpy as np
from io_scene_fbx import export_fbx_bin
from mathutils import Matrix, Vector

import blender
import movements
import png
from skeleton import NAMES

# Vertices with metres and Y up, so that Unity shows scale 1 and no rotation.
UNITY_FBX = {
    "apply_scale_options": "FBX_SCALE_ALL",
    "bake_space_transform": True,
    "axis_forward": "-Z",
    "axis_up": "Y",
}


def unity_pictures(folder, name, pictures):
    """Writes the pictures of a material, given by role. Returns the paths of colours and normals."""
    base = folder / f"{name}_BaseMap.png"
    normal = folder / f"{name}_Normal.png"  # glTF and Unity agree that green points up
    save_original(pictures[blender.BASE_COLOUR], base)
    save_original(pictures[blender.NORMAL], normal)
    # One picture serves the metallic and the occlusion slot of URP and the mask map of HDRP:
    # red metallic, green occlusion, alpha smoothness.
    orm = blender.pixels(pictures[blender.ORM])
    mask = np.stack([orm[..., 2], orm[..., 0], np.zeros_like(orm[..., 0]), 1 - orm[..., 1]], axis=-1)
    blender.save_pixels(mask, folder / f"{name}_MaskMap.png")
    return base, normal


def unity_model(folder, name, levels, shapes):
    """Unity makes a LOD group from the names. It has no names for collision shapes, so these get
    their own file; inside the model they would be visible."""
    for number, level in enumerate(levels):
        rename(level, f"{name}_LOD{number}")
    for number, shape in enumerate(shapes):
        rename(shape, f"{name}_COL_{number:02}")
    save_fbx(folder / f"{name}.fbx", levels, **UNITY_FBX)
    if shapes:
        save_fbx(folder / f"{name}_collision.fbx", shapes, **UNITY_FBX)


def unreal_pictures(folder, name, pictures):
    """Writes the pictures of a material, given by role. Returns the paths of colours and normals."""
    base = folder / f"T_{name}_BC.png"
    normal = folder / f"T_{name}_N.png"
    save_original(pictures[blender.BASE_COLOUR], base)
    save_original(pictures[blender.ORM], folder / f"T_{name}_ORM.png")
    # Unreal follows DirectX, where green points down.
    blender.save_pixels(blender.green_flipped(pictures[blender.NORMAL]), normal)
    return base, normal


def unreal_model(folder, name, levels, shapes):
    """Unreal finds levels of detail in an FBX LOD group, and collision by the UCX_ prefix followed
    by the name of the most detailed mesh. The group must have a name of its own (Unreal 5.5)."""
    for number, level in enumerate(levels):
        rename(level, f"SM_{name}" if number == 0 else f"SM_{name}_LOD{number}")
    for number, shape in enumerate(shapes):
        rename(shape, f"UCX_SM_{name}_{number:02}")
    # Unreal counts in centimetres and has Z up, like Blender. With both in the vertices, nothing is
    # left to convert.
    for thing in levels + shapes:
        thing.data.transform(Matrix.Scale(100, 4))
    bpy.context.scene.unit_settings.scale_length = 0.01
    group = _lod_group(name, levels)
    save_fbx(folder / f"SM_{name}.fbx", group + levels + shapes, axis_forward="Y", axis_up="Z")


def _lod_group(name, levels):
    """The parent of all levels, or nothing if there is only one level."""
    if len(levels) == 1:
        return []
    group = bpy.data.objects.new(f"LODGroup_{name}", None)
    group["fbx_type"] = "LodGroup"  # the exporter writes this as the type of the node
    bpy.context.scene.collection.objects.link(group)
    for level in levels:
        level.parent = group
    return [group]


def rename(thing, name):
    # An object that already has the name would force a number onto this one.
    for collection in (bpy.data.objects, bpy.data.meshes):
        if (other := collection.get(name)) and other not in (thing, thing.data):
            other.name = f"{name}_old"
    thing.name = thing.data.name = name


def fbx_material(name, base, normal):
    """A plain material that points to the new files. FBX knows no other textures than these two."""
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    nodes, links = material.node_tree.nodes, material.node_tree.links
    shader = next(node for node in nodes if node.type == "BSDF_PRINCIPLED")
    colour = nodes.new("ShaderNodeTexImage")
    colour.image = bpy.data.images.load(str(base))
    links.new(colour.outputs["Color"], shader.inputs["Base Color"])
    bumps = nodes.new("ShaderNodeTexImage")
    bumps.image = bpy.data.images.load(str(normal))
    bumps.image.colorspace_settings.name = "Non-Color"
    direction = nodes.new("ShaderNodeNormalMap")
    links.new(bumps.outputs["Color"], direction.inputs["Color"])
    links.new(direction.outputs["Normal"], shader.inputs["Normal"])
    return material


def save_fbx(path, things, bake_anim=False, **options):
    # The exporter writes absolute texture paths, which would tell everybody the user's folders.
    export_fbx_bin._gen_vid_path = lambda image, _: (Path(image.filepath).name,) * 2
    for thing in bpy.data.objects:
        thing.select_set(thing in things)
    bpy.ops.export_scene.fbx(
        filepath=str(path),
        use_selection=True,
        object_types={"EMPTY", "MESH", "ARMATURE"},
        # With normals and one smoothing group for the whole surface, no importer has to guess.
        mesh_smooth_type="FACE",
        add_leaf_bones=False,
        bake_anim=bake_anim,
        **options,
    )


def save_original(image, path):
    """Writes the picture exactly as it is in the model or in its file."""
    if image.packed_file:
        path.write_bytes(image.packed_file.data)
    else:
        png.copy(image.filepath, path)


def write_readme(folder, *lines):
    (folder / "README.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")


# The bones of a character as the Unreal mannequin calls them.
UNREAL_BONES = {
    "Root": "root",
    "Hips": "pelvis",
    "Spine": "spine_01",
    "Chest": "spine_02",
    "UpperChest": "spine_03",
    "Neck": "neck_01",
    "Head": "head",
    "Shoulder": "clavicle",
    "UpperArm": "upperarm",
    "LowerArm": "lowerarm",
    "Hand": "hand",
    "UpperLeg": "thigh",
    "LowerLeg": "calf",
    "Foot": "foot",
    "Toes": "ball",
}

# Import settings for Godot, as it writes them itself. Everything that is missing here gets its usual
# value, except for the last line: without it, Godot takes the file for one from an older version.
GODOT_SETTINGS = """[remap]

importer="scene"
importer_version=1

[params]

_subresources={{
{loops}"nodes": {{
{player}"PATH:Skeleton3D": {{
"retarget/bone_map": Object(BoneMap,"profile":Object(SkeletonProfileHumanoid,"script":null),{bones}),
"retarget/rest_fixer/fix_silhouette/enable": true,
"retarget/rest_fixer/fix_silhouette/filter": Array[StringName]([{untouched}]),
"retarget/rest_fixer/fix_silhouette/threshold": 1.0
}}
}}
}}
gltf/texture_map_mode=1
"""


# Godot leaves out frames that lie almost between their neighbours. At the end of a leg, that "almost" is
# up to two centimetres, so a foot on the ground would tremble.
GODOT_PLAYER = """"PATH:AnimationPlayer": {
"optimizer/enabled": false
},
"""


def write_godot_settings(path, skeleton, chosen=()):
    """Tells Godot that this is a humanoid. On import it then gives all bones the directions that
    animations for humanoids count on, and stretches the arms out as in these animations. The other
    bones keep their pose: a flat foot or a bent neck is the shape of this character. Godot changes the
    movements inside of the file accordingly, so they still show the same."""
    names = [bone.name for bone in skeleton.data.bones]
    loops = [f'"{movement.id}": {{\n"settings/loop_mode": 1\n}}' for movement in chosen if movement.loops]
    path.write_text(GODOT_SETTINGS.format(
        loops='"animations": {\n' + ",\n".join(loops) + "\n},\n" if loops else "",
        player=GODOT_PLAYER if chosen else "",
        bones=",".join(f'"bone_map/{name}":&"{name}"' for name in names),
        untouched=", ".join(f'&"{name}"' for name in names if not name.endswith(("UpperArm", "LowerArm"))),
    ), encoding="utf-8")


def unity_character(folder, name, levels, skeleton, chosen=()):
    """Unity makes a LOD group from the names, and a humanoid from the names of the bones. The chosen
    movements become animations inside of the same file."""
    for number, level in enumerate(levels):
        rename(level, f"{name}_LOD{number}")
    # Blender cannot bake its axes into a skeleton while it exports. So everything is turned before,
    # and the exporter only has to say which axes these are.
    _transform(Matrix.Rotation(np.radians(-90), 4, "X"), levels, skeleton)
    _root_becomes_the_object(skeleton, levels)
    save_character_fbx(
        folder / f"{name}.fbx", [skeleton, *levels],
        _actions(skeleton, chosen, {bone: bone for bone in NAMES}, Matrix()),
        apply_scale_options="FBX_SCALE_ALL", axis_forward="-Z", axis_up="Y",
    )


def unreal_character(folder, name, levels, skeleton, chosen=()):
    """Like `unreal_model`: centimetres, and levels of detail in a LOD group. Unreal wants every
    animation in a file of its own, with the skeleton only."""
    for number, level in enumerate(levels):
        rename(level, f"SK_{name}" if number == 0 else f"SK_{name}_LOD{number}")
    names = rename_bones(skeleton, lambda bone, side: UNREAL_BONES[bone] + (f"_{side.lower()}" if side else ""))
    _transform(Matrix.Scale(100, 4), levels, skeleton)
    bpy.context.scene.unit_settings.scale_length = 0.01
    _root_becomes_the_object(skeleton, levels)
    group = _lod_group(name, levels)
    save_character_fbx(folder / f"SK_{name}.fbx", [*group, skeleton, *levels], axis_forward="Y", axis_up="Z")
    for level in levels:
        bpy.data.objects.remove(level)  # would be bent for every frame
    space = Matrix.Rotation(np.radians(90), 4, "X") @ Matrix.Scale(100, 4)
    for action in _actions(skeleton, chosen, names, space):
        path = folder / f"A_{name}_{unreal_name(action.name)}.fbx"
        save_character_fbx(path, [skeleton], [action], axis_forward="Y", axis_up="Z")


def unreal_name(movement):
    """Unreal likes names LikeThis better than names_like_this."""
    return "".join(word.capitalize() for word in movement.split("_"))


def rename_bones(skeleton, name):
    """`name` gets the word for a bone and its side, "L", "R" or "". The surface follows the new names.
    Returns the new names by the old ones."""
    names = {}
    for bone in skeleton.data.bones:
        side = next((side for side in ("Left", "Right") if bone.name.startswith(side)), "")
        names[bone.name] = name(bone.name.removeprefix(side), side[:1])
    for old, new in names.items():
        skeleton.data.bones[old].name = new
    return names


def _actions(skeleton, chosen, names, space):
    """The movements as actions of a skeleton whose root is its object. `space` takes our space (see
    `skeleton`) to that of the file, and `names` says what our bones are called there."""
    bones = [None, *[skeleton.data.bones[names[name]] for name in NAMES[1:]]]
    back = np.array(space.inverted().to_3x3())
    size = space.to_scale()[0]
    heads = np.array([skeleton.location, *[skeleton.location + bone.head_local for bone in bones[1:]]]) @ back.T
    rests = np.array([np.eye(3), *[back * size @ np.array(bone.matrix_local.to_3x3()) for bone in bones[1:]]])
    actions = []
    for movement in chosen:
        turns, places = movements.follow(movement, heads)
        still = np.tile(np.eye(3), (1, len(NAMES), 1, 1))
        away = movements.seen_from_parent(still, rests).swapaxes(-1, -2) @ movements.seen_from_parent(turns, rests)
        action = bpy.data.actions.new(movement.id)
        slot = action.slots.new("OBJECT", skeleton.name)
        curves = action.layers.new("Layer").strips.new(type="KEYFRAME").channelbag(slot, ensure=True).fcurves
        hips = (places[:, movements.HIPS] - heads[movements.HIPS]) @ rests[movements.HIPS] * size
        _add_curves(curves, bones[movements.HIPS], "location", hips)
        for index, bone in enumerate(bones[1:], 1):
            _add_curves(curves, bone, "rotation_quaternion", movements.quaternions(away[:, index])[:, [3, 0, 1, 2]])
        actions.append(action)
    return actions


def _add_curves(curves, bone, kind, values):
    """One curve for each column, with a key in every frame from 0 on."""
    for column in range(values.shape[1]):
        points = curves.new(f'pose.bones["{bone.name}"].{kind}', index=column).keyframe_points
        points.add(len(values))
        points.foreach_set("co", np.column_stack([np.arange(len(values)), values[:, column]]).ravel())


def _transform(matrix, levels, skeleton):
    for thing in (skeleton, *levels):
        thing.data.transform(matrix)


def _root_becomes_the_object(skeleton, levels):
    """The exporter writes the skeleton object as one more bone above the root, which all animations
    would have to know. So the object takes the place and the name of the root bone. It is not
    turned, and it holds no part of the surface."""
    for level in levels:
        level.parent = None
    root = next(bone for bone in skeleton.data.bones if not bone.parent)
    name, place = root.name, root.head_local.copy()
    with _editing(skeleton) as bones:
        bones.remove(bones[name])
    skeleton.data.transform(Matrix.Translation(-place))
    skeleton.location = place
    rename(skeleton, name)


@contextmanager
def _editing(skeleton):
    """The bones in the only form in which Blender lets them be moved, added and removed."""
    bpy.context.view_layer.objects.active = skeleton
    bpy.ops.object.mode_set(mode="EDIT")
    yield skeleton.data.edit_bones
    bpy.ops.object.mode_set(mode="OBJECT")


def save_character_fbx(path, things, actions=(), **options):
    write_attribute, find_animations = export_fbx_bin.fbx_data_empty_elements, export_fbx_bin.fbx_animations

    def write_bone_attribute(parent, thing, scene_data):
        """Says that the skeleton object is a bone. The exporter only says so in one of two places."""
        if thing.type != "ARMATURE":
            write_attribute(parent, thing, scene_data)
            return
        key = export_fbx_bin.get_fbx_uuid_from_key(scene_data.data_empties[thing])
        attribute = export_fbx_bin.elem_data_single_int64(parent, b"NodeAttribute", key)
        attribute.add_string(export_fbx_bin.fbx_name_class(thing.name.encode(), b"NodeAttribute"))
        attribute.add_string(b"LimbNode")
        export_fbx_bin.elem_data_single_string(attribute, b"TypeFlags", b"Skeleton")

    export_fbx_bin.fbx_data_empty_elements = write_bone_attribute
    export_fbx_bin.fbx_animations = lambda scene_data: _takes(scene_data, actions)
    if actions:
        bpy.context.scene.render.fps = movements.FRAMES_PER_SECOND
    try:
        save_fbx(
            path, things, bake_anim=bool(actions), armature_nodetype="LIMBNODE", use_space_transform=False,
            # Leaves out only what lies on a straight line anyway.
            bake_anim_simplify_factor=0.01, **options,
        )
    finally:
        export_fbx_bin.fbx_data_empty_elements = write_attribute
        export_fbx_bin.fbx_animations = find_animations


def _takes(scene_data, actions):
    """What the exporter's `fbx_animations` returns, but every animation has the plain name of its
    action, and only the skeleton takes part."""
    skeleton = next(thing for thing in scene_data.objects if thing.is_object and thing.type == "ARMATURE")
    animations = skeleton.bdata.animation_data_create()
    takes = []
    for action in actions:
        animations.action, animations.action_slot = action, action.slots[0]
        takes.append(export_fbx_bin.fbx_animations_do(
            scene_data, action, *action.frame_range, True, objects={skeleton}, force_keep=True,
        ))
    # The file itself shows the character at rest.
    skeleton.bdata.animation_data_clear()
    for bone in skeleton.bdata.pose.bones:
        bone.matrix_basis = Matrix()
    bpy.context.view_layer.update()
    animated = {(bone, kind) for take in takes for bone, (_, curves) in take[1].items() for kind in curves}
    return takes, animated, 0, max(take[5] for take in takes)


def save_character_glb(path):
    """Like `blender.save_glb`, with the skeleton and without the object that holds it in Blender."""
    bpy.ops.export_scene.gltf(
        filepath=str(path),
        export_format="GLB",
        export_extras=False,
        export_tangents=False,
        export_animations=False,
        export_morph=False,
        export_skins=True,
        export_influence_nb=4,
        export_armature_object_remove=True,
    )


def blender_skeleton(skeleton, level):
    """Every bone reaches to the next one and turns around its X axis where a joint bends. The names
    end like Blender's mirror tools expect it. Returns the new names by the old ones."""
    top = max(vertex.co.z for vertex in level.data.vertices)
    with _editing(skeleton) as bones:
        for bone in bones:
            bone.tail, front = _tip(bones, bone, top)
            if bone.length < 0.01:  # Blender deletes bones without a length
                bone.tail = bone.head + Vector((0, 0, 0.01))
            bone.align_roll(front)
    return rename_bones(skeleton, lambda bone, side: f"{bone}.{side}" if side else bone)


def _tip(bones, bone, top):
    """Where a bone ends, and where its Z axis points."""
    forward, up = Vector((0, -1, 0)), Vector((0, 0, 1))
    kind = bone.name.removeprefix("Left").removeprefix("Right")
    before = bone.head - bone.parent.head if bone.parent else None
    if kind == "Root":
        return bone.head + 0.2 * top * forward, up  # flat on the ground, out of the way
    if kind == "Head":
        return Vector((*bone.head.xy, max(top, bone.head.z + 0.01))), forward
    if kind == "Hand":
        return bone.head + before * 0.4, forward
    if kind == "Toes":
        return bone.head + 0.5 * before.length * forward, up
    follower = {"Hips": "Spine", "UpperChest": "Neck"}.get(kind) or bone.children[0].name
    return bones[follower].head.copy(), up if kind == "Foot" else forward
