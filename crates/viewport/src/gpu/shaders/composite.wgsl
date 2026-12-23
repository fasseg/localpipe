// Puts the finished picture of a viewer into the window, or turns it into the values of a
// picture file.

struct Placing {
    /// The top left corner of the viewer in the target, in pixels.
    corner: vec2<f32>,
    /// Pixels of the picture per pixel of the target, in each direction. More than one
    /// smooths the edges further.
    reduce: u32,
    /// What the target expects; one of the constants below.
    values: u32,
}

/// Light, multiplied with the coverage: for a target that stores colours for the eye itself.
const LIGHT: u32 = 0u;
/// Colours for the eye, multiplied with the coverage: for a window that mixes colours the
/// way web pages do.
const EYE: u32 = 1u;
/// Colours for the eye with the coverage beside them: for picture files.
const FILE: u32 = 2u;

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> placing: Placing;

@vertex
fn vertex(@builtin(vertex_index) corner: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(corner & 1u) * 4.0 - 1.0, f32(corner >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn for_the_eye(light: vec3<f32>) -> vec3<f32> {
    let low = light * 12.92;
    let high = 1.055 * pow(light, vec3(1.0 / 2.4)) - 0.055;
    return select(high, low, light <= vec3(0.0031308));
}

@fragment
fn fragment(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let first = vec2<i32>(floor(at.xy - placing.corner)) * i32(placing.reduce);
    let size = vec2<i32>(textureDimensions(picture));
    if any(first < vec2(0)) || any(first + i32(placing.reduce) > size) {
        discard;
    }
    var sum = vec4(0.0);
    for (var y = 0; y < i32(placing.reduce); y++) {
        for (var x = 0; x < i32(placing.reduce); x++) {
            sum += textureLoad(picture, first + vec2(x, y), 0);
        }
    }
    let pixel = sum / f32(placing.reduce * placing.reduce);
    if placing.values == LIGHT {
        return pixel;
    }
    let colour = for_the_eye(pixel.rgb / max(pixel.a, 1e-5));
    if placing.values == EYE {
        return vec4(colour * pixel.a, pixel.a);
    }
    return vec4(colour, pixel.a);
}
