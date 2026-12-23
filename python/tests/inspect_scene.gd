# Prints what Godot made of an imported scene as JSON. Used by test_export.py.
extends SceneTree


func _init() -> void:
	var scene: Node = load(OS.get_cmdline_user_args()[0]).instantiate()
	var found := {"meshes": [], "bodies": []}
	_visit(scene, found)
	scene.free()
	print("RESULT " + JSON.stringify(found))
	quit()


func _visit(node: Node, found: Dictionary) -> void:
	if node is MeshInstance3D:
		var box: AABB = node.transform * node.get_aabb()
		var material: BaseMaterial3D = node.mesh.surface_get_material(0)
		var mesh := RenderingServer.mesh_get_surface(node.mesh.get_rid(), 0)
		found.meshes.append({
			"name": node.name,
			"low": [box.position.x, box.position.y, box.position.z],
			"high": [box.end.x, box.end.y, box.end.z],
			"surfaces": node.mesh.get_surface_count(),
			"textures": [
				material.albedo_texture != null,
				material.normal_enabled and material.normal_texture != null,
				material.roughness_texture != null,
				material.metallic_texture != null,
				material.ao_enabled and material.ao_texture != null,
			],
			"metallic": material.metallic,
			"roughness": material.roughness,
			"culled": material.cull_mode == BaseMaterial3D.CULL_BACK,
			"levels": mesh.get("lods", []).size(),
			"bumps": _share_of_bumps(node.mesh, material.normal_texture.get_image()),
		})
	if node is StaticBody3D:
		for child in node.get_children():
			if child is CollisionShape3D:
				var points: PackedVector3Array = child.shape.points if child.shape is ConvexPolygonShape3D else PackedVector3Array()
				found.bodies.append({"name": node.name, "parent": node.get_parent().name, "type": child.shape.get_class(), "points": points.size()})
	for child in node.get_children():
		_visit(child, found)


# How much of the relief leans away from the middle of the side (-X or +X) it is on, by the rule of
# Godot's shader. Only means something for the model with one bump on each side.
func _share_of_bumps(mesh: Mesh, picture: Image) -> float:
	if picture.is_compressed():
		picture.decompress()
	var arrays := mesh.surface_get_arrays(0)
	var width: float = mesh.get_aabb().end.x
	var bumps := 0
	var total := 0
	for i in arrays[Mesh.ARRAY_VERTEX].size():
		var place: Vector2 = (arrays[Mesh.ARRAY_TEX_UV][i] * Vector2(picture.get_size())).clamp(Vector2.ZERO, Vector2(picture.get_size()) - Vector2.ONE)
		var colour := picture.get_pixelv(Vector2i(place))
		var lean := Vector2(colour.r, colour.g) * 2.0 - Vector2.ONE
		if lean.length() < 0.2:
			continue
		var tangents: PackedFloat32Array = arrays[Mesh.ARRAY_TANGENT]
		var tangent := Vector3(tangents[i * 4], tangents[i * 4 + 1], tangents[i * 4 + 2])
		var binormal: Vector3 = arrays[Mesh.ARRAY_NORMAL][i].cross(tangent) * tangents[i * 4 + 3]
		var point: Vector3 = arrays[Mesh.ARRAY_VERTEX][i]
		var middle := Vector3(signf(point.x) * width, 0, 0)
		total += 1
		if (tangent * lean.x + binormal * lean.y).dot(point - middle) > 0:
			bumps += 1
	return float(bumps) / maxi(total, 1)
