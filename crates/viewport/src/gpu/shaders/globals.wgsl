// What all shaders of one viewer know about the picture they draw.

struct Globals {
    /// From the world to the screen.
    camera: mat4x4<f32>,
    /// From the world to the shadow map of the main light.
    shadow: mat4x4<f32>,
    eye: vec4<f32>,
    /// The direction towards the main light.
    light: vec4<f32>,
    /// The middle of the model and the radius of a ball around it.
    subject: vec4<f32>,
    /// Cosine and sine of the angle by which the studio is turned, the height of the ground,
    /// and physical pixels per logical one.
    studio: vec4<f32>,
    /// Scale and offset that place texture coordinates in the flat view.
    flat: vec4<f32>,
    /// What the user sets for a material: the strength of its relief, and its gloss.
    look: vec4<f32>,
    /// Width and height of the picture in pixels, how many times wider than the model the
    /// shadow map is (more than 1 for a pose that reaches further than the model in rest).
    picture: vec4<f32>,
    /// One of the `SHADING` numbers, and whether the wireframe and the grid are shown.
    shading: u32,
    wireframe: u32,
    grid: u32,
    /// Where metal is: one of the `METAL` numbers.
    metal: u32,
}

const LIT: u32 = 0u;
const CLAY: u32 = 1u;
const COLOUR: u32 = 2u;
const NORMALS: u32 = 3u;
const ROUGHNESS: u32 = 4u;
const METALLIC: u32 = 5u;

const METAL_AS_STORED: u32 = 0u;
const METAL_NONE: u32 = 1u;
const METAL_ALL: u32 = 2u;
const METAL_GREY_PARTS: u32 = 3u;

@group(0) @binding(0) var<uniform> globals: Globals;
