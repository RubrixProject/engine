// From light without an upper limit to what a screen can show.

@group(0) @binding(0) var<uniform> shot: Shot;
// Which of the two exists depends on the number of samples for each pixel.
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(1) var samples: texture_multisampled_2d<f32>;

@vertex fn whole_picture(@builtin(vertex_index) corner: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32(corner & 1u), f32(corner >> 1u)) * 4.0 - 1.0, 0.0, 1.0);
}

// Bright light becomes white slowly, as on film. Formula by Narkowicz for the curve of ACES.
fn tone(light: vec3f) -> vec3f {
    let c = min(light * shot.exposure, vec3f(1000.0));
    return saturate((c * (2.51 * c + 0.03)) / (c * (2.43 * c + 0.59) + 0.14));
}

// Moves every pixel by up to half a step of the 256 that a screen has. Without it, even surfaces show rings where one
// step ends. The pattern is by Jimenez. A step is about 2 * sqrt(light) / 255 wide.
fn spread(light: vec3f, at: vec2f) -> vec4f {
    let noise = fract(52.9829189 * fract(dot(floor(at), vec2f(0.06711056, 0.00583715)))) - 0.5;
    return vec4f(light + max(2.0 * sqrt(light), vec3f(0.08)) * (noise / 255.0), 1.0);
}

@fragment fn tone_one(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return spread(tone(textureLoad(picture, vec2i(at.xy), 0).rgb), at.xy);
}

// Each sample on its own, and the average afterwards. The other way round, a bright lamp would have hard edges.
@fragment fn tone_four(@builtin(position) at: vec4f) -> @location(0) vec4f {
    var sum = vec3f(0.0);
    for (var n = 0; n < 4; n++) {
        sum += tone(textureLoad(samples, vec2i(at.xy), n).rgb);
    }
    return spread(sum / 4.0, at.xy);
}
