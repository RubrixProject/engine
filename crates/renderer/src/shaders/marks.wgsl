// Flat marks on top of a finished picture, such as letters.

@group(0) @binding(0) var<uniform> shot: Shot;
@group(0) @binding(1) var<storage, read> marks: array<Mark>;
// How far each place is inside of a shape. The edge is at a half.
@group(0) @binding(2) var ink: texture_2d<f32>;
@group(0) @binding(3) var smooth_ink: sampler;

struct Spot {
    @builtin(position) at: vec4f,
    @location(0) ink: vec2f,
    @location(1) @interpolate(flat) colour: vec3f,
    // Pixels of the picture between the values 0 and 1.
    @location(2) @interpolate(flat) pixels: f32,
}

// How wide the dark rim around a mark is, as a difference of these values.
const RIM = 0.3;

@vertex fn mark_corner(@builtin(vertex_index) vertex: u32) -> Spot {
    let mark = marks[vertex / 6u];
    var corners = array(vec2f(0.0, 0.0), vec2f(0.0, 1.0), vec2f(1.0, 1.0), vec2f(0.0, 0.0), vec2f(1.0, 1.0), vec2f(1.0, 0.0));
    let corner = corners[vertex % 6u];
    let height = 2.0 / shot.pixel_height;
    let away = mix(mark.low, mark.high, corner) * height * vec2f(shot.pixel_width, shot.pixel_height);
    let at = mark.anchor * 2.0 - 1.0 + away;
    return Spot(
        vec4f(at.x, -at.y, 0.0, 1.0),
        mix(mark.ink_low, mark.ink_high, corner),
        light(unpack4x8unorm(mark.colour).rgb),
        mark.soft * height,
    );
}

@fragment fn mark(spot: Spot) -> @location(0) vec4f {
    let inside = textureSampleLevel(ink, smooth_ink, spot.ink, 0.0).r - 0.5;
    let shape = saturate(inside * spot.pixels + 0.5);
    let rim = saturate((inside + RIM) * spot.pixels + 0.5);
    // White letters stay readable in front of the sky, and dark ones do not need the rim.
    let bright = dot(spot.colour, vec3f(0.3, 0.6, 0.1));
    return vec4f(spot.colour * shape, max(shape, rim * 0.75 * saturate(bright * 8.0)));
}
