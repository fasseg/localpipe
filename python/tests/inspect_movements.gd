# Prints how the animations of imported characters move as JSON. Used by test_movements_export.py.
# Argument: a dictionary from the names of files to dictionaries from the names of animations to times.
extends SceneTree


func _init() -> void:
	var wanted: Dictionary = JSON.parse_string(OS.get_cmdline_user_args()[0])
	var found := {}
	for file in wanted:
		found[file] = _inspect("res://" + file, wanted[file])
	print("RESULT " + JSON.stringify(found))
	quit()


func _inspect(path: String, times: Dictionary) -> Dictionary:
	var scene: Node = load(path).instantiate()
	root.add_child(scene)
	var skeleton: Skeleton3D = scene.find_children("*", "Skeleton3D", true, false)[0]
	var found := {"rest": _places(skeleton), "animations": {}, "poses": {}, "played_on": {}}
	var players := scene.find_children("*", "AnimationPlayer", true, false)
	if players.is_empty():
		return found
	var player: AnimationPlayer = players[0]
	for name in player.get_animation_list():
		var animation := player.get_animation(name)
		found.animations[name] = {"length": animation.length, "loops": animation.loop_mode == Animation.LOOP_LINEAR}
	for name in times:
		found.poses[name] = []
		for time in times[name]:
			player.play(name)
			player.seek(time, true)
			found.poses[name].append(_places(skeleton))
		# A tenth of a second past the end: a loop has started again, everything else stands still.
		player.stop()
		player.play(name)
		player.advance(0)
		for step in roundi((player.current_animation_length + 0.1) * 60):
			player.advance(1.0 / 60)
		found.played_on[name] = _places(skeleton)
	scene.free()
	return found


# Where every bone begins in the world.
func _places(skeleton: Skeleton3D) -> Dictionary:
	var places := {}
	for bone in skeleton.get_bone_count():
		var place := (_place(skeleton) * _pose(skeleton, bone)).origin
		places[skeleton.get_bone_name(bone)] = [place.x, place.y, place.z]
	return places


func _place(node: Node) -> Transform3D:
	var place := Transform3D()
	while node:
		if node is Node3D:
			place = node.transform * place
		node = node.get_parent()
	return place


func _pose(skeleton: Skeleton3D, bone: int) -> Transform3D:
	var pose := skeleton.get_bone_pose(bone)
	var parent := skeleton.get_bone_parent(bone)
	return _pose(skeleton, parent) * pose if parent >= 0 else pose
