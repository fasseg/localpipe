// Halves a texture. With a colour texture the graphics card averages light, not numbers,
// so small versions do not get darker.

@group(0) @binding(0) var larger: texture_2d<f32>;
@group(0) @binding(1) var linear: sampler;

struct Whole {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) corner: u32) -> Whole {
    let at = vec2(f32(corner & 1u) * 2.0, f32(corner >> 1u) * 2.0);
    return Whole(vec4(at * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0), at);
}

@fragment
fn fragment(in: Whole) -> @location(0) vec4<f32> {
    return textureSampleLevel(larger, linear, in.uv, 0.0);
}
