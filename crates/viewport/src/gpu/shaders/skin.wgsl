// Moves the surface of a character with its bones. The code that puts the shaders together
// adds `MAX_BONES` and the place where `bones` is bound.

struct Bones {
    /// For every bone, from where the surface is in rest to where the pose puts it.
    from_rest: array<mat4x4<f32>, MAX_BONES>,
}

/// The bones that a corner follows, and how much. The weights add up to one.
struct Skin {
    @location(4) bones: vec4<u32>,
    @location(5) weights: vec4<f32>,
}

fn posed(skin: Skin) -> mat4x4<f32> {
    return bones.from_rest[skin.bones.x] * skin.weights.x
        + bones.from_rest[skin.bones.y] * skin.weights.y
        + bones.from_rest[skin.bones.z] * skin.weights.z
        + bones.from_rest[skin.bones.w] * skin.weights.w;
}
