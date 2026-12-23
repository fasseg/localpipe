
// ---------------------------------------------------------------------------------------------
// Marks: rings and lines that are drawn over everything else, in the pixels of the picture.
// Their edges are smoothed by how much of a pixel they cover.

/// Width of the dark border around every mark, in logical pixels.
const MARK_BORDER: f32 = 1.0;
const MARK_BORDER_COLOUR: vec4<f32> = vec4(0.004, 0.004, 0.004, 0.86);
/// How much a ring darkens what is seen through it.
const RING_SHADE: f32 = 0.22;

struct Mark {
    /// The middle of a ring, or where a line begins. In pixels from the top left corner.
    @location(0) start: vec2<f32>,
    /// Where a line ends. The same as `start` in a ring.
    @location(1) end: vec2<f32>,
    /// Light, not multiplied with its coverage.
    @location(2) colour: vec4<f32>,
    /// Of a ring: the radius of the middle of its band, half the width of the band, how much
    /// of its colour fills its inside, and the radius of the dot in its middle. Of a line:
    /// half its width, and three times -1.
    @location(3) shape: vec4<f32>,
    @builtin(vertex_index) corner: u32,
}

struct OnMark {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) start: vec2<f32>,
    @location(1) @interpolate(flat) end: vec2<f32>,
    @location(2) @interpolate(flat) colour: vec4<f32>,
    @location(3) @interpolate(flat) shape: vec4<f32>,
}

@vertex
fn mark_vertex(mark: Mark) -> OnMark {
    var corners = array(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
    // A box around all of it.
    let reach = mark.shape.x + max(mark.shape.y, 0.0) + (MARK_BORDER + 1.0) * globals.studio.w + 1.0;
    let low = min(mark.start, mark.end) - reach;
    let high = max(mark.start, mark.end) + reach;
    let at = mix(low, high, corners[mark.corner]);
    let place = at / globals.picture.xy * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    return OnMark(vec4(place, 0.0, 1.0), mark.start, mark.end, mark.colour, mark.shape);
}

/// `above` over `below`, both multiplied with their coverage.
fn over(above: vec4<f32>, below: vec4<f32>) -> vec4<f32> {
    return above + below * (1.0 - above.a);
}

@fragment
fn mark_fragment(in: OnMark) -> @location(0) vec4<f32> {
    let at = in.position.xy;
    // How far outside of the coloured shape the pixel is, and how much it is shaded or filled
    // by the inside of a ring.
    var outside: f32;
    var inside = vec4(0.0);
    if in.shape.y < 0.0 {
        let along = in.end - in.start;
        let part = clamp(dot(at - in.start, along) / max(dot(along, along), 1e-6), 0.0, 1.0);
        outside = length(at - in.start - along * part) - in.shape.x;
    } else {
        let from_middle = length(at - in.start);
        outside = min(abs(from_middle - in.shape.x) - in.shape.y, from_middle - in.shape.w);
        let within = clamp(0.5 - (from_middle - in.shape.x), 0.0, 1.0);
        inside = over(vec4(in.colour.rgb, 1.0) * in.shape.z, vec4(0.0, 0.0, 0.0, RING_SHADE)) * within;
    }
    let coloured = clamp(0.5 - outside, 0.0, 1.0) * in.colour.a;
    let border = clamp(0.5 - (outside - MARK_BORDER * globals.studio.w), 0.0, 1.0) * in.colour.a;
    let dark = vec4(MARK_BORDER_COLOUR.rgb, 1.0) * MARK_BORDER_COLOUR.a * border;
    let seen = over(vec4(in.colour.rgb, 1.0) * coloured, over(dark, inside * in.colour.a));
    if seen.a <= 0.0 {
        discard;
    }
    return seen;
}
