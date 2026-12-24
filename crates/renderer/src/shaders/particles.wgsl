// Particles: small discs that always face the eye. Where they are follows from the age of their effect alone.

// So many belong to each effect. See `EACH` in particles.rs.
const EACH = 32u;

@group(2) @binding(3) var<storage, read> bursts: array<Burst>;

struct Point {
    @builtin(position) at: vec4f,
    // From -1 to 1 in both directions, 0 in the middle.
    @location(0) side: vec2f,
    // Light that it adds, and the share of the light behind it that it takes away.
    @location(1) @interpolate(flat) light: vec3f,
    @location(2) @interpolate(flat) opacity: f32,
}

// The next number from 0 to 1. PCG by O'Neill.
fn random(state: ptr<function, u32>) -> f32 {
    *state = *state * 747796405u + 2891336453u;
    let word = ((*state >> ((*state >> 28u) + 4u)) ^ *state) * 277803737u;
    return f32((word >> 22u) ^ word) / 4294967296.0;
}

// Light that falls on something without a direction, such as smoke. One look into one shadow map is enough for it.
fn light_around(place: vec3f) -> vec3f {
    var sun = 1.0;
    for (var step = 0u; step < shot.steps; step++) {
        let at = (shot.shadows[step] * vec4f(place, 1.0)).xyz;
        if inside(at) > 0.0 {
            sun = textureSampleCompareLevel(shadow_maps, shadow_edge, at.xy * vec2f(0.5, -0.5) + 0.5, step, at.z);
            break;
        }
    }
    return sky_light(0.4) + shot.sun_light * (0.55 * sun);
}

@vertex fn particle_corner(@builtin(vertex_index) vertex: u32) -> Point {
    let corner = vertex % 6u;
    let number = vertex / 6u;
    let burst = bursts[number / EACH];
    let kind = KINDS[burst.kind];
    var state = burst.seed * 2654435769u + (number % EACH) * 374761393u;
    _ = random(&state);

    let life = mix(kind.life.x, kind.life.y, random(&state));
    let part = burst.age / life;
    let up = random(&state) * 2.0 - 1.0;
    let turn = random(&state) * 6.2831853;
    let flat_part = sqrt(1.0 - up * up);
    let ball = vec3f(flat_part * cos(turn), up, flat_part * sin(turn));
    let way = vec3f(ball.x, ball.y * kind.rise.x + kind.rise.y, ball.z);
    let speed = way * mix(kind.speed.x, kind.speed.y, random(&state));
    let phase = random(&state) * 6.2831853;

    // The air takes speed away, until only falling or rising is left.
    let left = exp(-kind.drag * burst.age);
    let falling = vec3f(0.0, -kind.gravity / kind.drag, 0.0);
    let now = falling + (speed - falling) * left;
    var place = way * kind.start + falling * burst.age + (speed - falling) * ((1.0 - left) / kind.drag);
    let size = mix(kind.size.x, kind.size.y, sqrt(saturate(part)));
    if kind.opacity > 0.0 {
        // A cloud that reaches into the ground would show a hard line there.
        place.y = max(place.y, size * 0.8);
    }
    let centre = burst.place + place * burst.scale;
    let distance = dot(centre, shot.forward);

    // Smaller than a pixel it would flicker, so it stays as large as one, and becomes weaker instead.
    let pixel = length(shot.up) * shot.pixel_height * max(distance, 0.0);
    let radius = max(size * burst.scale, 0.75 * pixel);
    let whole = square(size * burst.scale / radius);

    // Fast sparks are lines in the direction in which they fly.
    let right = normalize(shot.right);
    let above = normalize(shot.up);
    let flight = vec2f(dot(now, right), dot(now, above)) * (kind.streak * burst.scale);
    let long = length(flight);
    let along = select(vec2f(1.0, 0.0), flight / max(long, 1e-6), long > 1e-6);
    var corners = array(vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, -1.0), vec2f(1.0, 1.0), vec2f(-1.0, 1.0));
    let at = corners[corner];
    let moved = along * (at.x * (radius + long)) + vec2f(-along.y, along.x) * (at.y * radius);
    let world = centre + right * moved.x + above * moved.y;

    var point: Point;
    if part >= 1.0 || distance < shot.near {
        // Gone, or behind the eye: a triangle without a surface.
        point.at = vec4f(0.0, 0.0, 0.0, 1.0);
        return point;
    }
    // The same as the lens of the camera, see `Camera::clip`.
    let clip = vec2f(dot(world, shot.right) / dot(shot.right, shot.right), dot(world, shot.up) / dot(shot.up, shot.up));
    point.at = vec4f(clip, shot.near, dot(world, shot.forward));
    point.side = at;

    // Appears quickly, and goes slowly. Right in front of the eye, nobody wants to see it.
    let here = smoothstep(0.0, 0.06, part) * (1.0 - part * part) * whole * saturate((distance - shot.near) * 1.6);
    let colour = mix(kind.colour, kind.late_colour, part);
    if kind.opacity > 0.0 {
        point.opacity = kind.opacity * here;
        point.light = fogged(colour * light_around(centre), centre) * point.opacity;
    } else {
        let twinkle = mix(1.0, 1.8 * square(sin(burst.age * 11.0 + phase)), kind.twinkle);
        point.light = colour * (here * twinkle * exp(-shot.fog * length(centre)));
        point.opacity = 0.0;
    }
    return point;
}

@fragment fn particle(point: Point) -> @location(0) vec4f {
    // Soft towards the edge, without a visible one. Blending four samples for each pixel is what particles cost, so the
    // part that nobody can see is left out: a third of the square.
    let from_middle = dot(point.side, point.side);
    if from_middle > 0.86 {
        discard;
    }
    let soft = square(1.0 - from_middle);
    return vec4f(point.light, point.opacity) * soft;
}
