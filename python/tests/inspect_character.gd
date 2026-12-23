# Prints what Godot made of imported characters as JSON. Used by test_character.py.
# Arguments: how to turn a bone in the space of the world (axis and degrees), then for every file its
# name and the bone to turn.
extends SceneTree


func _init() -> void:
	var arguments := OS.get_cmdline_user_args()
	var axis := Vector3(float(arguments[0]), float(arguments[1]), float(arguments[2]))
	var turn := Basis(axis.normalized(), deg_to_rad(float(arguments[3])))
	var found := {}
	for index in range(4, arguments.size(), 2):
		found[arguments[index]] = _inspect("res://" + arguments[index], arguments[index + 1], turn)
	print("RESULT " + JSON.stringify(found))
	quit()


func _inspect(path: String, bone_to_turn: String, turn: Basis) -> Dictionary:
	var scene: Node = load(path).instantiate()
	var skeletons := scene.find_children("*", "Skeleton3D", true, false)
	var skeleton: Skeleton3D = skeletons[0]
	var bones := []
	for bone in skeleton.get_bone_count():
		var parent := skeleton.get_bone_parent(bone)
		bones.append({
			"name": skeleton.get_bone_name(bone),
			"parent": skeleton.get_bone_name(parent) if parent >= 0 else "",
			"head": _list(_place(skeleton) * skeleton.get_bone_global_rest(bone).origin),
			"at_rest": skeleton.get_bone_pose(bone).is_equal_approx(skeleton.get_bone_rest(bone)),
		})
	var found := {
		"skeletons": skeletons.size(), "skeleton": skeleton.name, "unique": skeleton.unique_name_in_owner,
		"scale": skeleton.motion_scale, "bones": bones, "meshes": [], "from_reference": _from_reference(skeleton),
	}
	var meshes := scene.find_children("*", "MeshInstance3D", true, false)
	for mesh in meshes:
		var surface := RenderingServer.mesh_get_surface(mesh.mesh.get_rid(), 0)
		var material: BaseMaterial3D = mesh.mesh.surface_get_material(0)
		found.meshes.append({
			"name": mesh.name, "surfaces": mesh.mesh.get_surface_count(), "levels": surface.get("lods", []).size(),
			"skinned": mesh.skin != null and mesh.get_node(mesh.skeleton) == skeleton,
			"textures": material.albedo_texture != null and material.normal_texture != null,
			"roughness": material.roughness_texture != null,
			"still": _skinned(mesh, skeleton),
		})
	_turn(skeleton, skeleton.find_bone(bone_to_turn), turn)
	for index in meshes.size():
		found.meshes[index]["posed"] = _skinned(meshes[index], skeleton)
	scene.free()
	return found


# Where a node is in the world. The scene is not in the tree, so Godot itself does not tell.
func _place(node: Node) -> Transform3D:
	var place := Transform3D()
	while node:
		if node is Node3D:
			place = node.transform * place
		node = node.get_parent()
	return place


# Where a bone is in the space of its skeleton. Godot itself only updates this in a running scene.
func _pose(skeleton: Skeleton3D, bone: int) -> Transform3D:
	var pose := skeleton.get_bone_pose(bone)
	var parent := skeleton.get_bone_parent(bone)
	return _pose(skeleton, parent) * pose if parent >= 0 else pose


# Turns a bone and everything below it around the head of the bone.
func _turn(skeleton: Skeleton3D, bone: int, turn: Basis) -> void:
	var above := (_place(skeleton) * _pose(skeleton, skeleton.get_bone_parent(bone))).basis
	var pose := above.inverse() * turn * above * skeleton.get_bone_pose(bone).basis
	skeleton.set_bone_pose_rotation(bone, pose.get_rotation_quaternion())


# The positions and normals of all vertices in the world, computed as the graphics card does it.
func _skinned(mesh: MeshInstance3D, skeleton: Skeleton3D) -> Dictionary:
	var world := _place(skeleton)
	var moves: Array[Transform3D] = []
	for bind in mesh.skin.get_bind_count():
		var bone := mesh.skin.get_bind_bone(bind)
		if mesh.skin.get_bind_name(bind):
			bone = skeleton.find_bone(mesh.skin.get_bind_name(bind))
		moves.append(world * _pose(skeleton, bone) * mesh.skin.get_bind_pose(bind))
	var arrays := mesh.mesh.surface_get_arrays(0)
	var points: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
	var normals: PackedVector3Array = arrays[Mesh.ARRAY_NORMAL]
	var weights: PackedFloat32Array = arrays[Mesh.ARRAY_WEIGHTS]
	var bones: PackedInt32Array = arrays[Mesh.ARRAY_BONES]
	var width := weights.size() / points.size()
	for i in points.size():
		var point := Vector3.ZERO
		var normal := Vector3.ZERO
		for k in range(i * width, (i + 1) * width):
			point += weights[k] * (moves[bones[k]] * points[i])
			normal += weights[k] * (moves[bones[k]].basis * normals[i])
		points[i] = point
		normals[i] = normal.normalized()
	return {"points": _packed(points), "normals": _packed(normals)}


# How far, in degrees, the bones are turned away from the reference pose of a humanoid in Godot.
func _from_reference(skeleton: Skeleton3D) -> float:
	var profile := SkeletonProfileHumanoid.new()
	var worst := 0.0
	for index in profile.bone_size:
		var bone := skeleton.find_bone(profile.get_bone_name(index))
		if bone >= 0:
			var rest := skeleton.get_bone_rest(bone).basis.get_rotation_quaternion()
			worst = maxf(worst, rest.angle_to(profile.get_reference_pose(index).basis.get_rotation_quaternion()))
	return rad_to_deg(worst)


func _packed(values: PackedVector3Array) -> String:
	return Marshalls.raw_to_base64(values.to_byte_array())


func _list(value: Vector3) -> Array:
	return [value.x, value.y, value.z]
