// What a tool shows while somebody builds a scene: outlines around things, and a grid. Games never draw this.

// First everything that has an outline goes into a mask: red where a chosen thing is, green where nothing hides it, and
// blue where the thing is that somebody only points at.
struct Marking {
    view: u32,
    // Which of these numbers become 1, with 8 bits each.
    channels: u32,
}
var<immediate> marking: Marking;

@group(0) @binding(0) var<uniform> views: array<View, 16>;
@group(0) @binding(1) var<storage, read> objects: array<vec4u>;
@group(0) @binding(2) var<storage, read> meshes: array<MeshRow>;
@group(0) @binding(3) var<storage, read> materials: array<MaterialRow>;

@group(1) @binding(0) var textures: binding_array<texture_2d<f32>, 2048>;
@group(1) @binding(1) var repeating: sampler;

struct Corner {
    @builtin(position) at: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) material: u32,
}

// The same steps as for surfaces. Otherwise both would not lie at the same depth.
@vertex fn marked_corner(@location(0) place: vec4u, @location(2) uv: vec2f, @location(3) number: u32) -> Corner {
    let object = unpack_object(objects[number * 3u], objects[number * 3u + 1u], objects[number * 3u + 2u]);
    let mesh = &meshes[object.mesh];
    let corner = (*mesh).origin + vec3f(place.xyz) * (*mesh).step;
    let from_here = from_eye(object.cell, object.offset, views[marking.view].eye_cell, views[marking.view].eye) + turn(object.rotation, corner * object.scale);
    return Corner(
        views[marking.view].clip * vec4f(from_here, 1.0),
        (*mesh).uv_origin + uv * (65535.0 * (*mesh).uv_step),
        object.material + (place.w & 15u),
    );
}

@fragment fn marked_solid(corner: Corner) -> @location(0) vec4f {
    return unpack4x8unorm(marking.channels);
}

@fragment fn marked_thin(corner: Corner) -> @location(0) vec4f {
    let material = &materials[corner.material];
    if textureSample(textures[(*material).textures.x], repeating, corner.uv).a < (*material).cut_off {
        discard;
    }
    return unpack4x8unorm(marking.channels);
}

// Then every pixel looks around itself: is something chosen close by?
struct Lines {
    // Colour as light, and width in pixels.
    chosen: vec4f,
    // Of the rim outside of it. And how strong everything is where something hides the thing.
    chosen_rim: vec4f,
    pointed: vec4f,
    pointed_rim: vec4f,
}
var<immediate> lines: Lines;

@group(0) @binding(0) var mask: texture_2d<f32>;

// Pixels.
const RIM = 1.0;

@vertex fn whole_picture(@builtin(vertex_index) corner: u32) -> @builtin(position) vec4f {
    return vec4f(vec2f(f32(corner & 1u), f32(corner >> 1u)) * 4.0 - 1.0, 0.0, 1.0);
}

fn over(above: vec4f, below: vec4f) -> vec4f {
    return above + below * (1.0 - above.a);
}

// A line and the rim around it, as light with its share. Both lie outside of the thing, which keeps its own colours.
fn drawn(line: f32, wide: f32, own: f32, colour: vec3f, rim: vec3f) -> vec4f {
    let inner = line * (1.0 - own);
    let outer = wide * (1.0 - own) * 0.8;
    return over(vec4f(colour * inner, inner), vec4f(rim * outer, outer));
}

@fragment fn outline(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let here = vec2i(at.xy);
    let last = vec2i(textureDimensions(mask)) - 1;
    let own = textureLoad(mask, here, 0);
    let reach = i32(ceil(max(lines.chosen.w, lines.pointed.w) + RIM));
    // Line, line of what nothing hides, rim.
    var chosen = vec3f(0.0);
    var pointed = vec2f(0.0);
    for (var y = -reach; y <= reach; y++) {
        for (var x = -reach; x <= reach; x++) {
            let around = textureLoad(mask, clamp(here + vec2i(x, y), vec2i(0), last), 0);
            let away = length(vec2f(f32(x), f32(y)));
            let line = saturate(lines.chosen.w + 0.5 - away);
            chosen = max(chosen, vec3f(around.r * line, around.g * line, around.r * saturate(lines.chosen.w + RIM + 0.5 - away)));
            pointed = max(pointed, around.b * saturate(vec2f(lines.pointed.w, lines.pointed.w + RIM) + 0.5 - away));
        }
    }
    let seen = mix(lines.chosen_rim.w, 1.0, saturate(chosen.y / max(chosen.x, 0.001)));
    let above = drawn(chosen.x, chosen.z, own.r, lines.chosen.rgb, lines.chosen_rim.rgb) * seen;
    let below = drawn(pointed.x, pointed.y, own.b, lines.pointed.rgb, lines.pointed_rim.rgb) * lines.pointed_rim.w;
    // What is chosen already does not need a second line around it.
    return over(above, below * (1.0 - own.r));
}

// The grid lies in the world, and things hide it.
struct Grid {
    // Metres from a corner of the coarsest squares to the eye, in x and z.
    eye: vec2f,
    // How far above the grid the eye is.
    above: f32,
    // Side of the smallest squares.
    side: f32,
    // From the eye to the middle of the world, in x and z.
    middle: vec2f,
    // Beyond this many metres nothing is left of it.
    reach: f32,
    // From 0 to 1.
    strength: f32,
    // Codes of colours: all lines, and the two through the middle of the world.
    colour: u32,
    along_x: u32,
    along_z: u32,
    exposure: f32,
}
var<immediate> grid: Grid;

@group(0) @binding(0) var<uniform> shot: Shot;

struct Behind {
    @builtin(position) at: vec4f,
    @location(0) direction: vec3f,
}
struct Ground {
    @location(0) light: vec4f,
    @builtin(frag_depth) depth: f32,
}

@vertex fn grid_corner(@builtin(vertex_index) corner: u32) -> Behind {
    let at = vec2f(f32(corner & 1u), f32(corner >> 1u)) * 4.0 - 1.0;
    return Behind(vec4f(at, 0.0, 1.0), shot.forward + shot.right * at.x + shot.up * at.y);
}

// The light that a picture shows as this colour: the way back through `tone` in tone.wgsl.
fn light_for(code: u32) -> vec3f {
    let shown = light(unpack4x8unorm(code).rgb) * 0.98;
    let a = 2.51 - 2.43 * shown;
    let b = 0.03 - 0.59 * shown;
    return (sqrt(b * b + 0.56 * a * shown) - b) / (2.0 * a * grid.exposure);
}

// How much of a pixel lines cover that are one square apart. `wide` says how many squares a pixel is wide. Lines that
// would lie too close to each other are left out before they flicker.
fn squares(at: vec2f, wide: vec2f) -> f32 {
    let away = (0.5 - abs(fract(at) - 0.5)) / wide;
    let room = smoothstep(vec2f(4.0), vec2f(20.0), 1.0 / wide);
    let both = saturate(1.0 - away) * room;
    return max(both.x, both.y);
}

@fragment fn grid_lines(behind: Behind) -> Ground {
    let way = -grid.above / behind.direction.y;
    let at = behind.direction.xz * way;
    // Metres that a pixel covers here. Has to be known before anything is left out.
    let wide = max(vec2f(length(vec2f(dpdx(at.x), dpdy(at.x))), length(vec2f(dpdx(at.y), dpdy(at.y)))), vec2f(1e-6));
    if !(way > shot.near && way < grid.reach) {
        discard;
    }
    let place = grid.eye + at;
    let fine = squares(place / grid.side, wide / grid.side);
    let coarse = squares(place / (grid.side * 10.0), wide / (grid.side * 10.0));
    let axes = saturate(1.5 - abs(at - grid.middle) / wide);
    var colour = mix(light_for(grid.colour), light_for(grid.along_z), axes.x);
    colour = mix(colour, light_for(grid.along_x), axes.y);
    var strong = max(max(fine * 0.4, coarse) * grid.strength, max(axes.x, axes.y) * min(grid.strength * 2.0, 1.0));
    strong *= 1.0 - smoothstep(0.25, 1.0, way / grid.reach);
    // A little closer than it is, so that it wins against a floor at the same height.
    return Ground(vec4f(colour * strong, strong), shot.near / (way * 0.9995));
}
