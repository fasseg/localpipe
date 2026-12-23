// Draws the model as the main light sees it. Only the depth is kept.

@vertex
fn vertex(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return globals.shadow * vec4(position, 1.0);
}

@vertex
fn posed_vertex(@location(0) position: vec3<f32>, skin: Skin) -> @builtin(position) vec4<f32> {
    return globals.shadow * (posed(skin) * vec4(position, 1.0));
}
