// Surfaces of objects, and the sky behind them.

var<immediate> view: u32;

@group(0) @binding(0) var<uniform> views: array<View, 16>;
@group(0) @binding(1) var<storage, read> objects: array<vec4u>;
@group(0) @binding(2) var<storage, read> meshes: array<MeshRow>;
@group(0) @binding(3) var<storage, read> materials: array<MaterialRow>;

@group(1) @binding(0) var textures: binding_array<texture_2d<f32>, 2048>;
@group(1) @binding(1) var repeating: sampler;

struct Corner {
    @location(0) place: vec4u,
    @location(1) normal: vec2f,
    @location(2) uv: vec2f,
    // Never instance_index: DX12 leaves out the first instance there, without any error.
    @location(3) object: u32,
}

struct Point {
    @builtin(position) at: vec4f,
    @location(0) normal: vec3f,
    // Direction of u in the texture. The last number is -1 where the texture is mirrored.
    @location(1) along: vec4f,
    @location(2) uv: vec2f,
    @location(3) @interpolate(flat) colour: vec3f,
    @location(4) @interpolate(flat) material: u32,
}

// Where a pixel is, in metres from the eye. From its depth, because cards are not exact with numbers that they spread over
// a triangle: on a floor that is some kilometres wide, shadows would lie beside their places.
fn place_at(at: vec4f) -> vec3f {
    let side = shot.right * (at.x * shot.pixel_width - 1.0) + shot.up * (1.0 - at.y * shot.pixel_height);
    return (shot.forward + side) * (shot.near / at.z);
}

// The direction of a texture is stored as an angle around the normal. See `around` in mesh.rs.
fn direction_of_u(n: vec3f, more: u32) -> vec4f {
    let side = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (side + n.z);
    let b = n.x * n.y * a;
    let one = vec3f(1.0 + side * n.x * n.x * a, side * b, -side * n.x);
    let two = vec3f(b, side + n.y * n.y * a, -n.y);
    let angle = f32(more >> 5u) * (6.2831853 / 2048.0);
    return vec4f(one * cos(angle) + two * sin(angle), select(1.0, -1.0, (more & 16u) != 0u));
}

@vertex fn surface_corner(corner: Corner) -> Point {
    let object = unpack_object(objects[corner.object * 3u], objects[corner.object * 3u + 1u], objects[corner.object * 3u + 2u]);
    let mesh = &meshes[object.mesh];
    let place = (*mesh).origin + vec3f(corner.place.xyz) * (*mesh).step;
    let normal = unfold(corner.normal);
    let along = direction_of_u(normal, corner.place.w);
    var out: Point;
    let from_here = from_eye(object.cell, object.offset, views[view].eye_cell, views[view].eye) + turn(object.rotation, place * object.scale);
    out.at = views[view].clip * vec4f(from_here, 1.0);
    out.normal = turn(object.rotation, normal / object.scale);
    out.along = vec4f(turn(object.rotation, along.xyz * object.scale), along.w);
    // Attributes arrive as shares of 65,535.
    out.uv = (*mesh).uv_origin + corner.uv * (65535.0 * (*mesh).uv_step);
    out.colour = object.colour;
    out.material = object.material + (corner.place.w & 15u);
    return out;
}

// The colour of a surface at a point, and how opaque it is.
fn base_at(point: Point, dx: vec2f, dy: vec2f) -> vec4f {
    let material = &materials[point.material];
    var base = vec4f((*material).base * point.colour, 1.0);
    if (*material).textures.x != 0u {
        base *= textureSampleGrad(textures[(*material).textures.x], repeating, point.uv, dx, dy);
    }
    return base;
}

fn seen_from_eye(point: Point, base: vec3f, flat_normal: vec3f, dx: vec2f, dy: vec2f) -> vec4f {
    let material = &materials[point.material];
    var normal = flat_normal;
    if (*material).normal_strength > 0.0 {
        // Only x and y are stored. Green points up in the texture, as in glTF.
        let stored = textureSampleGrad(textures[(*material).textures.y], repeating, point.uv, dx, dy).xy * 2.0 - 1.0;
        let bent = vec3f(stored * (*material).normal_strength, sqrt(max(1.0 - dot(stored, stored), 0.0)));
        let along = normalize(point.along.xyz - flat_normal * dot(flat_normal, point.along.xyz));
        let up = cross(flat_normal, along) * point.along.w;
        normal = normalize(along * bent.x + up * bent.y + flat_normal * max(bent.z, 0.05));
    }
    var surface = vec3f(1.0, (*material).roughness, (*material).metal);
    if (*material).textures.z != 0u {
        surface *= textureSampleGrad(textures[(*material).textures.z], repeating, point.uv, dx, dy).rgb;
    }
    var glow = (*material).glow;
    if (*material).textures.w != 0u {
        glow *= textureSampleGrad(textures[(*material).textures.w], repeating, point.uv, dx, dy).rgb;
    }

    var look: Look;
    look.place = place_at(point.at);
    look.normal = normal;
    look.flat_normal = flat_normal;
    look.open = mix(1.0, surface.x, (*material).occlusion_strength);
    look.diffuse = base * (1.0 - surface.z);
    look.mirror = mix(vec3f(0.04), base, surface.z);
    // Where the normal changes within a pixel, highlights must become wider, or they would flicker (Kaplanyan).
    let bend_x = dpdx(normal);
    let bend_y = dpdy(normal);
    let bend = min(0.25 * (dot(bend_x, bend_x) + dot(bend_y, bend_y)), 0.18);
    look.roughness = sqrt(sqrt(saturate(square(square(clamp(surface.y, 0.06, 1.0))) + bend)));
    return vec4f(fogged(lit(look) + glow, look.place), 1.0);
}

@fragment fn surface_solid(point: Point) -> @location(0) vec4f {
    let dx = dpdx(point.uv);
    let dy = dpdy(point.uv);
    return seen_from_eye(point, base_at(point, dx, dy).rgb, normalize(point.normal), dx, dy);
}

// The normal of a triangle that is seen from behind. It is mirrored at the triangle, not turned round: the normals of
// grass point up like those of the ground, and do so on both sides.
fn from_behind(normal: vec3f, place: vec3f) -> vec3f {
    let across = normalize(cross(dpdx(place), dpdy(place)));
    return normal - across * (2.0 * dot(normal, across));
}

// Leaves and fences: seen from both sides, with holes. Never with sample_mask, which would make the edges of holes
// smooth: wgpu 31 declares it wrongly for Vulkan, and AMD's driver crashes.
@fragment fn surface_thin(point: Point, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let dx = dpdx(point.uv);
    let dy = dpdy(point.uv);
    let base = base_at(point, dx, dy);
    if base.a < materials[point.material].cut_off {
        discard;
    }
    let normal = normalize(point.normal);
    return seen_from_eye(point, base.rgb, select(from_behind(normal, place_at(point.at)), normal, front), dx, dy);
}

struct Behind {
    @builtin(position) at: vec4f,
    @location(0) direction: vec3f,
}

// One triangle that covers the whole picture, infinitely far away.
@vertex fn sky_corner(@builtin(vertex_index) corner: u32) -> Behind {
    let at = vec2f(f32(corner & 1u), f32(corner >> 1u)) * 4.0 - 1.0;
    let direction = shot.forward + shot.right * at.x + shot.up * at.y;
    return Behind(vec4f(at, 0.0, 1.0), direction);
}

@fragment fn sky_behind(behind: Behind) -> @location(0) vec4f {
    let direction = normalize(behind.direction);
    // Close to the horizon there is so much air that it hides everything, as fog does.
    let clear = smoothstep(0.0, 0.25, direction.y);
    var light = mix(air(direction), sky(direction.y), clear);
    let towards_sun = dot(direction, shot.sun);
    light += shot.sun_light * (30.0 * smoothstep(0.99992, 0.99997, towards_sun) + 0.25 * pow(max(towards_sun, 0.0), 250.0));
    return vec4f(light, 1.0);
}
