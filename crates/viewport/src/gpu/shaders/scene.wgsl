// Everything a viewer shows: the model with its materials in the light of the studio, the
// ground with shadow and grid, the collision shapes, and the flat view of the texture.
//
// All of it is drawn as light and brought to the range of a screen right here, before the
// samples of a pixel are averaged, so that bright edges come out as smooth as dark ones.

@group(0) @binding(1) var studio_blurred: texture_cube<f32>;
@group(0) @binding(2) var studio_matt: texture_cube<f32>;
@group(0) @binding(3) var reflection_table: texture_2d<f32>;
@group(0) @binding(4) var linear: sampler;
@group(0) @binding(5) var shadow_map: texture_depth_2d;
@group(0) @binding(6) var shadow_test: sampler_comparison;

struct Material {
    colour: vec4<f32>,
    metallic: f32,
    roughness: f32,
    /// Strength of the normal texture.
    relief: f32,
    /// Strength of the occlusion texture.
    occlusion: f32,
    /// 1 if the inside is shown too, otherwise 0.
    both_sides: f32,
}

@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var colour_map: texture_2d<f32>;
@group(1) @binding(2) var colour_sampler: sampler;
@group(1) @binding(3) var surface_map: texture_2d<f32>;
@group(1) @binding(4) var surface_sampler: sampler;
@group(1) @binding(5) var normal_map: texture_2d<f32>;
@group(1) @binding(6) var normal_sampler: sampler;
@group(1) @binding(7) var occlusion_map: texture_2d<f32>;
@group(1) @binding(8) var occlusion_sampler: sampler;

/// How bright the main light makes a matt white surface that faces it. With the tent of
/// `studio.wgsl` around it, a surface in full light shows its base colour about as it is
/// stored, and one in the shadow of the model is clearly darker.
const MAIN_LIGHT_MATT: f32 = 0.46;
/// Softness of shadows in model radii: on the model itself, and on the ground.
const SHADOW_ON_MODEL: f32 = 0.008;
const SHADOW_ON_GROUND: f32 = 0.04;
/// How dark the shadow on the ground gets.
const GROUND_SHADOW: f32 = 0.5;
/// What the clay of the plain grey view is made of.
const CLAY_COLOUR: f32 = 0.36;
const CLAY_ROUGHNESS: f32 = 0.62;

// ---------------------------------------------------------------------------------------------
// Light

/// A direction of the world as the turned studio sees it.
fn in_studio(direction: vec3<f32>) -> vec3<f32> {
    let turn = globals.studio.xy;
    return vec3(
        turn.x * direction.x - turn.y * direction.z,
        direction.y,
        turn.y * direction.x + turn.x * direction.z,
    );
}

/// How much of the main light reaches a point: 1 in the open, 0 in full shadow. `spread` is
/// the softness in the world's units; more `taps` make a wide spread smoother.
fn main_light_reaching(world: vec3<f32>, spread: f32, taps: i32) -> f32 {
    let place = globals.shadow * vec4(world, 1.0);
    let middle = place.xy * vec2(0.5, -0.5) + 0.5;
    let depth = min(place.z, 1.0);
    let reach = spread / (SHADOW_SIDE * globals.subject.w * globals.picture.z);
    var reaching = 0.0;
    for (var tap = 0; tap < taps; tap++) {
        // An even spiral over a disc.
        let angle = f32(tap) * 2.39996323;
        let from_middle = sqrt((f32(tap) + 0.5) / f32(taps)) * reach;
        let at = middle + vec2(cos(angle), sin(angle)) * from_middle;
        reaching += textureSampleCompareLevel(shadow_map, shadow_test, at, depth);
    }
    return reaching / f32(taps);
}

/// The curve between light and screen, after the "PBR Neutral" curve of the Khronos Group:
/// values up to about 0.8 stay as they are, so colours are shown as they were painted;
/// brighter ones are bent softly towards white instead of being cut off. At the dark end the
/// curve takes away some of the sheen that lies on every surface in a bright room and turns
/// dark wood grey. Only half of what the original takes: that one is made for a room that is
/// bright all around and makes dark metal nearly black in ours, which has a floor.
fn for_screen(light: vec3<f32>) -> vec3<f32> {
    const SHEEN: f32 = 0.02;
    const BEND_FROM: f32 = 0.78;
    const FADE: f32 = 0.15;
    var colour = light;
    let low = min(colour.r, min(colour.g, colour.b));
    colour -= select(SHEEN, low - low * low / (4.0 * SHEEN), low < 2.0 * SHEEN);
    let peak = max(colour.r, max(colour.g, colour.b));
    if peak < BEND_FROM {
        return colour;
    }
    let rest = 1.0 - BEND_FROM;
    let bent = 1.0 - rest * rest / (peak + rest - BEND_FROM);
    colour *= bent / peak;
    let white = 1.0 - 1.0 / (FADE * (peak - bent) + 1.0);
    return mix(colour, vec3(bent), white);
}

/// Turns a value that should be seen as it is, such as a roughness, into the light that
/// a screen shows as that value.
fn as_value(value: vec3<f32>) -> vec3<f32> {
    let low = value / 12.92;
    let high = pow((value + 0.055) / 1.055, vec3(2.4));
    return select(high, low, value <= vec3(0.04045));
}

struct Surface {
    colour: vec3<f32>,
    metallic: f32,
    roughness: f32,
    /// How open the surface is to light from all around; 0 in deep cracks.
    open: f32,
    /// The direction the surface faces, with the relief of the normal texture.
    normal: vec3<f32>,
    /// The same without the relief.
    shape: vec3<f32>,
}

/// The light that leaves a point of a surface towards the eye.
fn lit(surface: Surface, world: vec3<f32>) -> vec3<f32> {
    let normal = surface.normal;
    let to_eye = normalize(globals.eye.xyz - world);
    let n_v = clamp(dot(normal, to_eye), 1e-4, 1.0);

    let matt = surface.colour * (1.0 - surface.metallic);
    let mirror = mix(vec3(0.04), surface.colour, surface.metallic);

    // A surface that curves a lot within one pixel would flicker with tiny highlights;
    // treating it as rougher there shows their average instead.
    let across = dpdx(surface.shape);
    let down = dpdy(surface.shape);
    let bumpy = min(0.5 * (dot(across, across) + dot(down, down)), 0.18);
    let roughness = clamp(surface.roughness, 0.03, 1.0);
    let alpha = sqrt(clamp(pow(roughness, 4.0) + bumpy, 0.0, 1.0));
    let rough = sqrt(alpha);

    // The main light, as far as the model itself does not stand in its way. The spot is
    // looked up a little above the surface, or the surface would shade itself.
    let to_light = globals.light.xyz;
    let n_l = dot(normal, to_light);
    var reaching = 1.0;
    if dot(surface.shape, to_light) > 0.0 {
        let slope = sqrt(1.0 - min(n_l * n_l, 1.0));
        let spread = SHADOW_ON_MODEL * globals.subject.w;
        let above = world + surface.shape * spread * (0.4 + 1.6 * slope);
        reaching = main_light_reaching(above, spread, 16);
    }

    // The studio all around: reflections, and the even light on matt colours.
    let table = textureSampleLevel(reflection_table, linear, vec2(n_v, rough), 0.0).xy;
    let grazing = max(vec3(1.0 - rough), mirror) - mirror;
    let edge = mirror + grazing * pow(1.0 - n_v, 5.0);
    let once = edge * table.x + table.y;
    // Light that bounces between the tiny mirrors of a rough surface is not lost.
    let lost = 1.0 - (table.x + table.y);
    let average = mirror + (1.0 - mirror) / 21.0;
    let again = once * average * lost / (1.0 - average * lost);
    let soaked = matt * (1.0 - once - again);

    var around = textureSampleLevel(studio_matt, linear, in_studio(normal), 0.0).rgb * surface.open;
    around += MAIN_LIGHT_MATT * max(n_l, 0.0) * reaching;
    let towards = reflect(-to_eye, normal);
    let blur = sqrt(rough) * (BLUR_LEVELS - 1.0);
    var mirrored = textureSampleLevel(studio_blurred, linear, in_studio(towards), blur).rgb;
    // Cracks hide reflections as well, the more the rougher the surface is.
    let open = surface.open;
    mirrored *= clamp(pow(n_v + open, exp2(-16.0 * rough - 1.0)) - 1.0 + open, 0.0, 1.0);
    // A reflection cannot come from below the surface itself.
    mirrored *= clamp(1.0 + dot(towards, surface.shape) * 4.0, 0.0, 1.0);
    // In the shadow of the main light, its lamp is not mirrored either. Rough surfaces
    // mirror it from further away.
    let at_lamp = smoothstep(mix(0.85, 0.2, rough), mix(0.97, 0.8, rough), dot(towards, to_light));
    mirrored *= mix(1.0, mix(1.0, reaching, 0.8), at_lamp);
    return once * mirrored + (again + soaked) * around;
}

/// How much a line along the sides of a triangle covers a pixel. `distances` are 0 on a side
/// and 1 in the corner across; `width` is in pixels.
fn outline(distances: vec3<f32>, width: f32) -> f32 {
    let per_pixel = fwidth(distances);
    let pixels = distances / max(per_pixel, vec3(1e-6));
    let nearest = min(pixels.x, min(pixels.y, pixels.z));
    return 1.0 - smoothstep(width - 0.5, width + 0.5, nearest);
}

/// How much the wireframe covers a pixel of a triangle. Where triangles are only a few pixels
/// large, the lines get thinner and fainter, so that a dense mesh stays a picture of the model
/// and does not turn into a patch of the line colour.
fn wireframe(distances: vec3<f32>) -> f32 {
    let per_pixel = fwidth(distances);
    let room = 1.0 / max(max(per_pixel.x, max(per_pixel.y, per_pixel.z)), 1e-6);
    let space = clamp(room / (9.0 * globals.studio.w), 0.0, 1.0);
    return outline(distances, mix(0.2, 0.5, space) * globals.studio.w) * mix(0.14, 0.7, space);
}

// ---------------------------------------------------------------------------------------------
// The model

struct Corner {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @builtin(vertex_index) index: u32,
}

struct OnModel {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    /// 1 in one corner of the triangle and 0 on the side across, for each corner.
    @location(4) distances: vec3<f32>,
}

fn corner_distances(index: u32) -> vec3<f32> {
    let corner = index % 3u;
    return vec3(f32(corner == 0u), f32(corner == 1u), f32(corner == 2u));
}

@vertex
fn model_vertex(corner: Corner) -> OnModel {
    var out: OnModel;
    out.position = globals.camera * vec4(corner.position, 1.0);
    out.world = corner.position;
    out.normal = corner.normal;
    out.tangent = corner.tangent;
    out.uv = corner.uv;
    out.distances = corner_distances(corner.index);
    return out;
}

/// The same for a character in a pose.
@vertex
fn posed_vertex(corner: Corner, skin: Skin) -> OnModel {
    let pose = posed(skin);
    let world = pose * vec4(corner.position, 1.0);
    var out: OnModel;
    out.position = globals.camera * world;
    out.world = world.xyz;
    out.normal = (pose * vec4(corner.normal, 0.0)).xyz;
    out.tangent = vec4((pose * vec4(corner.tangent.xyz, 0.0)).xyz, corner.tangent.w);
    out.uv = corner.uv;
    out.distances = corner_distances(corner.index);
    return out;
}

/// `Look::roughness` of `lp_core::material`.
fn with_gloss(measured: f32) -> f32 {
    let gloss = clamp(globals.look.y, -1.0, 1.0);
    return measured * (1.0 - max(gloss, 0.0)) + (1.0 - measured) * max(-gloss, 0.0);
}

/// The number that a picture stores for a light; the way back from `as_value`.
fn as_stored(light: vec3<f32>) -> vec3<f32> {
    let low = light * 12.92;
    let high = 1.055 * pow(max(light, vec3(0.0031308)), vec3(1.0 / 2.4)) - 0.055;
    return select(high, low, light <= vec3(0.0031308));
}

/// `Metal::of` of `lp_core::material`. `colour` is light, `measured` what the files say.
fn metal(colour: vec3<f32>, measured: f32) -> f32 {
    switch globals.metal {
        case METAL_NONE: { return 0.0; }
        case METAL_ALL: { return 1.0; }
        case METAL_GREY_PARTS: {
            let stored = as_stored(colour);
            let high = max(stored.r, max(stored.g, stored.b));
            let low = min(stored.r, min(stored.g, stored.b));
            return 1.0 - smoothstep(0.2, 0.45, (high - low) / max(high, 0.05));
        }
        default: { return measured; }
    }
}

@fragment
fn model_fragment(in: OnModel, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let painted = textureSample(colour_map, colour_sampler, in.uv) * material.colour;
    let measured = textureSample(surface_map, surface_sampler, in.uv);
    let relief = textureSample(normal_map, normal_sampler, in.uv).xyz * 2.0 - 1.0;
    let shaded = textureSample(occlusion_map, occlusion_sampler, in.uv).r;

    if !front && material.both_sides == 0.0 {
        discard;
    }
    // Where both sides are shown, the back faces the other way.
    let outward = normalize(in.normal);
    let shape = select(-outward, outward, front);
    var surface: Surface;
    surface.shape = shape;
    surface.normal = shape;
    surface.colour = painted.rgb;
    surface.metallic = metal(painted.rgb, clamp(measured.b * material.metallic, 0.0, 1.0));
    surface.roughness = with_gloss(clamp(measured.g * material.roughness, 0.0, 1.0));
    surface.open = mix(1.0, shaded, material.occlusion);
    if in.tangent.w != 0.0 && globals.shading != CLAY {
        // The texture stores the relief for a surface that lies flat: red to the right,
        // green up, blue out of the surface.
        let right = normalize(in.tangent.xyz - outward * dot(outward, in.tangent.xyz));
        let up = cross(outward, right) * in.tangent.w;
        let tilted = vec3(relief.xy * material.relief * globals.look.x, max(relief.z, 1e-3));
        surface.normal = normalize(right * tilted.x + up * tilted.y + shape * tilted.z);
    }

    var colour: vec3<f32>;
    switch globals.shading {
        case CLAY: {
            surface.colour = vec3(CLAY_COLOUR);
            surface.metallic = 0.0;
            surface.roughness = CLAY_ROUGHNESS;
            surface.open = 1.0;
            colour = for_screen(lit(surface, in.world));
        }
        case COLOUR: { colour = surface.colour; }
        case NORMALS: { colour = as_value(surface.normal * 0.5 + 0.5); }
        case ROUGHNESS: { colour = as_value(vec3(surface.roughness)); }
        case METALLIC: { colour = as_value(vec3(surface.metallic)); }
        default: { colour = for_screen(lit(surface, in.world)); }
    }

    if globals.wireframe != 0u {
        // Dark lines on the grey clay, light ones on everything else.
        let line = vec3(select(0.9, 0.02, globals.shading == CLAY));
        colour = mix(colour, line, wireframe(in.distances));
    }
    return vec4(colour, 1.0);
}

// ---------------------------------------------------------------------------------------------
// The ground: the shadow of the main light, and a grid in metres

struct OnGround {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
}

@vertex
fn ground_vertex(@builtin(vertex_index) corner: u32) -> OnGround {
    // Two triangles that reach far past everything the grid shows.
    var corners = array(vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(1.0, -1.0), vec2(-1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, 1.0));
    let reach = globals.subject.w * 30.0;
    let at = globals.subject.xz + corners[corner] * reach;
    let world = vec3(at.x, globals.studio.z, at.y);
    return OnGround(globals.camera * vec4(world, 1.0), world);
}

/// How much grid lines every `cell` metres cover a pixel.
fn grid_lines(at: vec2<f32>, cell: f32) -> f32 {
    let cells = at / cell;
    let per_pixel = max(fwidth(cells), vec2(1e-6));
    let pixels = abs(fract(cells - 0.5) - 0.5) / per_pixel;
    let line = 1.0 - smoothstep(0.0, 1.0, min(pixels.x, pixels.y) / globals.studio.w);
    // Lines that would be closer together than a few pixels fade away.
    let crowded = max(per_pixel.x, per_pixel.y) * globals.studio.w;
    return line * (1.0 - smoothstep(0.06, 0.25, crowded));
}

@fragment
fn ground_fragment(in: OnGround) -> @location(0) vec4<f32> {
    let radius = globals.subject.w;
    let from_above = globals.eye.y > globals.studio.z;
    var shadow = 0.0;
    if from_above && globals.shading <= CLAY {
        let reaching = main_light_reaching(in.world, SHADOW_ON_GROUND * radius, 48);
        shadow = GROUND_SHADOW * (1.0 - reaching);
    }

    var lines = vec4(0.0);
    if globals.grid != 0u {
        let at = in.world.xz;
        let strength = max(
            max(grid_lines(at, 0.1) * 0.05, grid_lines(at, 1.0) * 0.17),
            grid_lines(at, 10.0) * 0.3,
        );
        lines = vec4(vec3(0.75), 1.0) * strength;
        // The two lines through the origin of the model, in the colours 3D programs use
        // for left-right and front-back.
        let per_pixel = max(fwidth(at), vec2(1e-6)) * globals.studio.w;
        let on_axis = 1.0 - smoothstep(vec2(0.25), vec2(1.25), abs(at) / per_pixel);
        lines = mix(lines, vec4(0.32, 0.45, 0.95, 1.0) * 0.45, on_axis.x);
        lines = mix(lines, vec4(0.92, 0.30, 0.32, 1.0) * 0.45, on_axis.y);
        // The grid ends softly some way from the model, and before the horizon, where it
        // would shimmer.
        let away = length(at - globals.subject.xz) / (radius * 5.0);
        let flat_on = abs(normalize(globals.eye.xyz - in.world).y);
        lines *= (1.0 - smoothstep(0.3, 1.0, away)) * smoothstep(0.02, 0.2, flat_on);
    }
    return vec4(lines.rgb, lines.a + shadow * (1.0 - lines.a));
}

// ---------------------------------------------------------------------------------------------
// Collision shapes

struct OnHull {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) distances: vec3<f32>,
    @location(2) colour: vec3<f32>,
}

@vertex
fn hull_vertex(
    @location(0) position: vec3<f32>,
    @location(1) distances: vec3<f32>,
    @location(2) colour: vec3<f32>,
) -> OnHull {
    return OnHull(globals.camera * vec4(position, 1.0), position, distances, colour);
}

@fragment
fn hull_fragment(in: OnHull) -> @location(0) vec4<f32> {
    // Flat faces, a little brighter towards the main light so that the shape can be read.
    let facing = normalize(cross(dpdy(in.world), dpdx(in.world)));
    let bright = 0.62 + 0.38 * clamp(dot(facing, globals.light.xyz) * 0.5 + 0.5, 0.0, 1.0);
    let fill = vec4(in.colour * bright, 1.0) * 0.26;
    let line = outline(in.distances, 0.75 * globals.studio.w) * 0.95;
    return mix(fill, vec4(in.colour, 1.0), line);
}

// ---------------------------------------------------------------------------------------------
// The flat view: the colour texture, and the triangles of the model spread out on it

struct OnTexture {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) distances: vec3<f32>,
}

fn flat_place(uv: vec2<f32>) -> vec4<f32> {
    return vec4(uv * globals.flat.xy + globals.flat.zw, 0.0, 1.0);
}

@vertex
fn texture_vertex(@builtin(vertex_index) corner: u32) -> OnTexture {
    var corners = array(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
    return OnTexture(flat_place(corners[corner]), corners[corner], vec3(1.0));
}

@fragment
fn texture_fragment(in: OnTexture) -> @location(0) vec4<f32> {
    let painted = textureSample(colour_map, colour_sampler, in.uv) * material.colour;
    return vec4(painted.rgb, 1.0);
}

@vertex
fn net_vertex(corner: Corner) -> OnTexture {
    return OnTexture(flat_place(corner.uv), corner.uv, corner_distances(corner.index));
}

@fragment
fn net_fragment(in: OnTexture) -> @location(0) vec4<f32> {
    return vec4(vec3(0.95), 1.0) * wireframe(in.distances);
}
