// Bakes the textures that the lighting reads, once: the studio blurred for every roughness,
// the light that reaches a matt surface, and a table for the brightness of reflections.

/// Evenly spread points in a square, without a table.
fn spread(index: u32, count: u32) -> vec2<f32> {
    return vec2(f32(index) / f32(count), f32(reverseBits(index)) * 2.3283064365386963e-10);
}

/// Three directions at right angles, the last one being `normal`.
fn frame_around(normal: vec3<f32>) -> mat3x3<f32> {
    let other = select(vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0), abs(normal.z) < 0.999);
    let side = normalize(cross(other, normal));
    return mat3x3(side, cross(normal, side), normal);
}

/// A direction in which a surface of the given roughness mirrors, picked by how often it
/// does (GGX), around +Z.
fn mirror_direction(at: vec2<f32>, alpha: f32) -> vec3<f32> {
    let angle = 2.0 * PI * at.x;
    let cosine = sqrt((1.0 - at.y) / (1.0 + (alpha * alpha - 1.0) * at.y));
    let sine = sqrt(max(1.0 - cosine * cosine, 0.0));
    return vec3(sine * cos(angle), sine * sin(angle), cosine);
}

/// How much of the tiny mirrors of a rough surface hide each other, for a light and a viewer
/// at the given cosines. Already divided by what the reflection formula divides by.
fn visibility(n_v: f32, n_l: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let towards_light = n_v * sqrt(n_l * n_l * (1.0 - a2) + a2);
    let towards_eye = n_l * sqrt(n_v * n_v * (1.0 - a2) + a2);
    return 0.5 / max(towards_light + towards_eye, 1e-5);
}

struct Baked {
    @builtin(position) position: vec4<f32>,
    /// From -1 to 1 across the picture, up being positive.
    @location(0) at: vec2<f32>,
    /// Which side of the cube, and for which roughness.
    @location(1) @interpolate(flat) side: u32,
    @location(2) @interpolate(flat) level: u32,
}

/// One triangle that covers the whole picture. The instance number says what to bake.
@vertex
fn whole(@builtin(vertex_index) corner: u32, @builtin(instance_index) job: u32) -> Baked {
    let at = vec2(f32(corner & 1u) * 4.0 - 1.0, f32(corner >> 1u) * 4.0 - 1.0);
    return Baked(vec4(at, 0.0, 1.0), at, job % 6u, job / 6u);
}

/// The direction through a point of one side of a cube texture.
fn cube_direction(side: u32, at: vec2<f32>) -> vec3<f32> {
    switch side {
        case 0u: { return normalize(vec3(1.0, at.y, -at.x)); }
        case 1u: { return normalize(vec3(-1.0, at.y, at.x)); }
        case 2u: { return normalize(vec3(at.x, 1.0, -at.y)); }
        case 3u: { return normalize(vec3(at.x, -1.0, at.y)); }
        case 4u: { return normalize(vec3(at.x, at.y, 1.0)); }
        default: { return normalize(vec3(-at.x, at.y, -1.0)); }
    }
}

/// The studio as a surface of some roughness mirrors it when looked at head-on.
@fragment
fn blurred(in: Baked) -> @location(0) vec4<f32> {
    let normal = cube_direction(in.side, in.at);
    if in.level == 0u {
        return vec4(studio(normal) + main_lamp(normal), 1.0);
    }
    let roughness = pow(f32(in.level) / (BLUR_LEVELS - 1.0), 2.0);
    let around = frame_around(normal);
    const SAMPLES: u32 = 512u;
    var light = vec3(0.0);
    var weight = 0.0;
    for (var index = 0u; index < SAMPLES; index++) {
        let half = around * mirror_direction(spread(index, SAMPLES), roughness * roughness);
        let towards = reflect(-normal, half);
        let facing = dot(normal, towards);
        if facing > 0.0 {
            light += (studio(towards) + main_lamp(towards)) * facing;
            weight += facing;
        }
    }
    return vec4(light / max(weight, 1e-4), 1.0);
}

/// All the light that reaches a matt surface, divided by pi. The main lamp is left out: its
/// light is added where the shadows are known.
@fragment
fn matt(in: Baked) -> @location(0) vec4<f32> {
    let around = frame_around(cube_direction(in.side, in.at));
    const SAMPLES: u32 = 2048u;
    var light = vec3(0.0);
    for (var index = 0u; index < SAMPLES; index++) {
        let at = spread(index, SAMPLES);
        let angle = 2.0 * PI * at.x;
        // More samples where the light counts more: near the normal.
        let towards = vec3(sqrt(at.y) * cos(angle), sqrt(at.y) * sin(angle), sqrt(1.0 - at.y));
        light += studio(around * towards);
    }
    return vec4(light / f32(SAMPLES), 1.0);
}

/// For a cosine of the viewing angle (across) and a roughness (down): how bright a reflection
/// is, as a factor and an offset for the reflectance of the material.
@fragment
fn table(in: Baked) -> @location(0) vec4<f32> {
    let n_v = max(in.at.x * 0.5 + 0.5, 1e-3);
    let roughness = 0.5 - in.at.y * 0.5;
    let alpha = roughness * roughness;
    let eye = vec3(sqrt(1.0 - n_v * n_v), 0.0, n_v);
    const SAMPLES: u32 = 1024u;
    var result = vec2(0.0);
    for (var index = 0u; index < SAMPLES; index++) {
        let half = mirror_direction(spread(index, SAMPLES), alpha);
        let v_h = dot(eye, half);
        let towards = 2.0 * v_h * half - eye;
        if towards.z > 0.0 && v_h > 0.0 {
            let seen = visibility(n_v, towards.z, alpha) * 4.0 * v_h * towards.z / max(half.z, 1e-5);
            let edge = pow(1.0 - v_h, 5.0);
            result += vec2(1.0 - edge, edge) * seen;
        }
    }
    return vec4(result / f32(SAMPLES), 0.0, 1.0);
}
