// The light of the viewer: a photo studio without colour. It is a formula and not a picture,
// so nothing has to be downloaded and nothing tints the materials. The studio turns with the
// viewer, as if the model stood on a turntable in front of fixed lamps.
//
// This file is put in front of the shaders that need the light: the one that draws models and
// the one that bakes the studio into textures.

const PI: f32 = 3.14159265;

/// A lamp behind a diffuser: a rectangle around `towards` that fades softly at its rim.
/// `size` is the tangent of half its width and height.
fn softbox(direction: vec3<f32>, towards: vec3<f32>, size: vec2<f32>, soft: f32) -> f32 {
    let facing = dot(direction, towards);
    if facing <= 0.0 {
        return 0.0;
    }
    let side = normalize(cross(vec3(0.0, 1.0, 0.0), towards));
    let up = cross(towards, side);
    let at = vec2(dot(direction, side), dot(direction, up)) / facing;
    let inside = (size - abs(at)) / soft;
    return smoothstep(0.0, 1.0, inside.x) * smoothstep(0.0, 1.0, inside.y);
}

/// The lamp of the main light as mirrors see it. Matt surfaces get its light from the
/// direction `MAIN_LIGHT` instead, where it can be held back by shadows.
fn main_lamp(direction: vec3<f32>) -> f32 {
    return 2.6 * softbox(direction, normalize(MAIN_LIGHT), vec2(0.50, 0.40), 0.16);
}

/// The light that arrives from a direction, without the main lamp: a light tent. Bright cloth
/// all around and above sends nearly as much light from everywhere as a white wall, so that
/// metal, which only shows what it mirrors, comes close to the brightness of a matt surface
/// of the same colour. What gives shapes their shaded sides are the darker parts:
/// the floor, the back, and a gap in the cloth at either side of the viewer. Three lamps
/// shine through the cloth: a wide one on the right that opens the shadows, a narrow one
/// from behind that draws the outline, and one above.
fn studio(direction: vec3<f32>) -> vec3<f32> {
    let cloth = mix(0.56, 0.90, smoothstep(-0.75, 0.55, direction.z));
    let floor_light = mix(0.32, 0.50, smoothstep(-0.5, 0.6, direction.z));
    var light = mix(floor_light, cloth, smoothstep(-0.30, 0.12, direction.y));

    // The gaps are upright strips to the left and right, a little in front of the model.
    let around = atan2(abs(direction.x), direction.z);
    let gap = 1.0 - smoothstep(0.07, 0.20, abs(around - 1.30));
    light *= 1.0 - 0.62 * gap * (1.0 - smoothstep(0.45, 0.85, direction.y));

    light += 0.55 * softbox(direction, normalize(vec3(0.90, 0.25, 0.42)), vec2(0.40, 0.60), 0.25);
    light += 1.9 * softbox(direction, normalize(vec3(0.42, 0.38, -0.82)), vec2(0.12, 0.55), 0.08);
    light += 0.7 * softbox(direction, normalize(vec3(0.0, 1.0, 0.12)), vec2(0.60, 0.40), 0.20);
    return vec3(light);
}
