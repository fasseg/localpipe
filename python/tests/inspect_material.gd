# Prints what Godot reads from exported materials as JSON. Used by test_material.py.
extends SceneTree


func _init() -> void:
	var found := []
	for path in OS.get_cmdline_user_args():
		var material: ORMMaterial3D = load(path)
		var textures := {}
		for name in ["albedo", "orm", "normal", "heightmap"]:
			var texture: Texture2D = material.get(name + "_texture")
			textures[name] = texture.resource_path.get_file() if texture else ""
		found.append({
			"textures": textures,
			"normal": material.normal_enabled,
			"occlusion": material.ao_enabled,
			"parallax": material.heightmap_enabled,
			"depth": material.heightmap_scale,
			"world": material.uv1_triplanar and material.uv1_world_triplanar,
			"scale": [material.uv1_scale.x, material.uv1_scale.y, material.uv1_scale.z],
		})
	print("RESULT " + JSON.stringify(found))
	quit()
