// Panels are made of finished colours, not of light: egui mixes sRGB codes, so the target holds codes too.
struct Inside {
    points: vec2f,
}
var<immediate> inside: Inside;

@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var smoothly: sampler;

struct Corner {
    @builtin(position) at: vec4f,
    @location(0) uv: vec2f,
    @location(1) colour: vec4f,
}

@vertex
fn corner(@location(0) at: vec2f, @location(1) uv: vec2f, @location(2) colour: vec4f) -> Corner {
    let place = at / inside.points * 2.0 - 1.0;
    return Corner(vec4f(place.x, -place.y, 0.0, 1.0), uv, colour);
}

@fragment
fn panel(in: Corner) -> @location(0) vec4f {
    return in.colour * textureSample(image, smoothly, in.uv);
}

// A picture of the renderer. Reading it gives light, which becomes a code again here.
@fragment
fn picture(in: Corner) -> @location(0) vec4f {
    let light = textureSample(image, smoothly, in.uv).rgb;
    let code = select(1.055 * pow(light, vec3f(1.0 / 2.4)) - 0.055, light * 12.92, light <= vec3f(0.0031308));
    return in.colour * vec4f(code, 1.0);
}
