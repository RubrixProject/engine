// Light of the sun, the sky and lamps. Shadows and fog.
//
// A light of 1 makes a white surface that faces it exactly as bright as 1. So there is no pi in these formulas.

@group(2) @binding(0) var<uniform> shot: Shot;
@group(2) @binding(1) var shadow_maps: texture_depth_2d_array;
@group(2) @binding(2) var shadow_edge: sampler_comparison;

// A point of a surface, ready for light.
struct Look {
    // Metres from the eye.
    place: vec3f,
    // Of the surface with its normal map, and of the triangle without it.
    normal: vec3f,
    flat_normal: vec3f,
    // Light that comes back in all directions, and share that is mirrored when looking straight at it.
    diffuse: vec3f,
    mirror: vec3f,
    roughness: f32,
    // How open it is to the sky: 0 in a deep corner.
    open: f32,
}

fn square(v: f32) -> f32 { return v * v; }

// The sky without the sun. `up` is the height of the direction, -1 to 1.
fn sky(up: f32) -> vec3f {
    let above = mix(shot.horizon, shot.zenith, 1.0 - exp(-4.0 * max(up, 0.0)));
    return mix(above, shot.ground, smoothstep(0.0, 0.25, -up));
}

// Light from the whole half of the world around a normal.
fn sky_light(up: f32) -> vec3f {
    let above = mix(shot.horizon, shot.zenith, 0.6);
    return mix(shot.ground, above, up * 0.5 + 0.5);
}

// The colour of a lot of air in this direction. Towards the sun it shines.
fn air(direction: vec3f) -> vec3f {
    let glow = pow(max(dot(direction, shot.sun), 0.0), 8.0);
    return shot.horizon + shot.sun_light * (0.12 * glow);
}

fn fogged(light: vec3f, place: vec3f) -> vec3f {
    let distance = length(place);
    let clear = exp(-shot.fog * distance);
    return light * clear + air(place / max(distance, 1e-4)) * (1.0 - clear);
}

// What comes back from one source of light: GGX, with the visibility term of Hammon.
fn reflected(look: Look, to_eye: vec3f, to_light: vec3f, light: vec3f) -> vec3f {
    let nl = dot(look.normal, to_light);
    if nl <= 0.0 {
        return vec3f(0.0);
    }
    let middle = normalize(to_eye + to_light);
    let nh = saturate(dot(look.normal, middle));
    let nv = max(dot(look.normal, to_eye), 1e-3);
    let alpha = look.roughness * look.roughness;
    let spread = alpha / ((nh * alpha * alpha - nh) * nh + 1.0);
    let seen = 0.5 / mix(2.0 * nl * nv, nl + nv, alpha);
    let share = look.mirror + (1.0 - look.mirror) * pow(1.0 - saturate(dot(to_eye, middle)), 5.0);
    return (look.diffuse * (1.0 - share) + share * (spread * spread * seen)) * nl * light;
}

// Light of the sky, spread by the surface. The share of the mirror is a formula by Karis for all roughnesses.
fn reflected_sky(look: Look, to_eye: vec3f) -> vec3f {
    let nv = max(dot(look.normal, to_eye), 1e-3);
    let r = look.roughness * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
    let a = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let share = look.mirror * (-1.04 * a + r.z) + (1.04 * a + r.w);
    let direction = reflect(-to_eye, look.normal);
    let mirrored = mix(sky(direction.y), sky_light(direction.y), square(look.roughness));
    // Corners hide the sky from mirrors less than from rough surfaces.
    let open = mix(1.0, look.open, look.roughness);
    return look.diffuse * sky_light(look.normal.y) * look.open + mirrored * share * open;
}

// Three samples next to each other. Written out, because DX12's compiler needs a second for loops around samples.
fn soft_row(step: u32, y: f32, x: vec3f, weights: vec3f, depth: f32) -> f32 {
    return dot(weights, vec3f(
        textureSampleCompareLevel(shadow_maps, shadow_edge, vec2f(x.x, y), step, depth),
        textureSampleCompareLevel(shadow_maps, shadow_edge, vec2f(x.y, y), step, depth),
        textureSampleCompareLevel(shadow_maps, shadow_edge, vec2f(x.z, y), step, depth),
    ));
}

// The share of light that gets through at one place of a shadow map: 9 samples that together cover 5x5 pixels
// smoothly (Castano). `at` goes from 0 to 1.
fn soft_edge(step: u32, at: vec2f, depth: f32) -> f32 {
    let size = f32(textureDimensions(shadow_maps).x);
    let place = at * size + 0.5;
    let corner = floor(place);
    let part = place - corner;
    let wide = vec3f(4.0 - 3.0 * part.x, 7.0, 1.0 + 3.0 * part.x);
    let high = vec3f(4.0 - 3.0 * part.y, 7.0, 1.0 + 3.0 * part.y);
    let x = (corner.x - 0.5 + vec3f(-2.0, 0.0, 2.0) + vec3f(3.0 - 2.0 * part.x, 3.0 + part.x, part.x) / wide) / size;
    let y = (corner.y - 0.5 + vec3f(-2.0, 0.0, 2.0) + vec3f(3.0 - 2.0 * part.y, 3.0 + part.y, part.y) / high) / size;
    let rows = vec3f(soft_row(step, y.x, x, wide, depth), soft_row(step, y.y, x, wide, depth), soft_row(step, y.z, x, wide, depth));
    return dot(high, rows) / 144.0;
}

// Is this place inside of a shadow map? 0 at its border, 1 a little further in.
fn inside(at: vec3f) -> f32 {
    let border = 1.0 - max(abs(at.x), abs(at.y));
    return select(0.0, saturate(border * 12.0), at.z > 0.0);
}

// The share of the sun that arrives here.
fn sunlight(look: Look) -> f32 {
    let share = length(look.place) / shot.reach;
    let slope = 1.0 - saturate(dot(look.flat_normal, shot.sun));
    var light = 0.0;
    // What the maps so far could not decide.
    var open = 1.0 - smoothstep(0.85, 1.0, share);
    let far = 1.0 - open;
    for (var step = 0u; step < shot.steps && open > 0.0; step++) {
        // Seen from a little above the surface, so that it does not lie in its own shadow. More where light grazes it.
        let lifted = look.place + look.flat_normal * (shot.texels[step] * (0.7 + 2.0 * slope));
        let at = (shot.shadows[step] * vec4f(lifted, 1.0)).xyz;
        // Close to the border of a map the next one takes over, without a visible line.
        let sure = open * inside(at);
        if sure > 0.0 {
            light += sure * soft_edge(step, at.xy * vec2f(0.5, -0.5) + 0.5, at.z);
            open -= sure;
        }
    }
    return light + open + far;
}

fn lit(look: Look) -> vec3f {
    let to_eye = -normalize(look.place);
    var light = reflected_sky(look, to_eye);
    if any(shot.sun_light > vec3f(0.0)) {
        light += reflected(look, to_eye, shot.sun, shot.sun_light) * sunlight(look);
    }
    for (var n = 0u; n < shot.lamps; n++) {
        let way = shot.lights[n].place - look.place;
        let far = dot(way, way);
        let reach = shot.lights[n].reach;
        if far < reach * reach {
            // Falls with the square of the distance, and smoothly to nothing at the reach.
            let end = square(1.0 - square(far / (reach * reach)));
            light += reflected(look, to_eye, way / sqrt(max(far, 1e-6)), shot.lights[n].light * (end / (far + 0.05)));
        }
    }
    return light;
}
