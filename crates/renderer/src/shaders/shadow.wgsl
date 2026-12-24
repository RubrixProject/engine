// What the sun sees: only how far away it is.

var<immediate> view: u32;

@group(0) @binding(0) var<uniform> views: array<View, 16>;
@group(0) @binding(1) var<storage, read> objects: array<vec4u>;
@group(0) @binding(2) var<storage, read> meshes: array<MeshRow>;
@group(0) @binding(3) var<storage, read> materials: array<MaterialRow>;

@group(1) @binding(0) var textures: binding_array<texture_2d<f32>, 2048>;
@group(1) @binding(1) var repeating: sampler;

fn place_of(corner: vec4u, object: Object) -> vec4f {
    let mesh = &meshes[object.mesh];
    let place = (*mesh).origin + vec3f(corner.xyz) * (*mesh).step;
    let seen = from_eye(object.cell, object.offset, views[view].eye_cell, views[view].eye) + turn(object.rotation, place * object.scale);
    return views[view].clip * vec4f(seen, 1.0);
}

@vertex fn shadow_solid(@location(0) place: vec4u, @location(3) object: u32) -> @builtin(position) vec4f {
    return place_of(place, unpack_object(objects[object * 3u], objects[object * 3u + 1u], objects[object * 3u + 2u]));
}

struct Point {
    @builtin(position) at: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) material: u32,
}

@vertex fn shadow_thin(@location(0) place: vec4u, @location(2) uv: vec2f, @location(3) number: u32) -> Point {
    let object = unpack_object(objects[number * 3u], objects[number * 3u + 1u], objects[number * 3u + 2u]);
    let mesh = &meshes[object.mesh];
    return Point(place_of(place, object), (*mesh).uv_origin + uv * (65535.0 * (*mesh).uv_step), object.material + (place.w & 15u));
}

@fragment fn shadow_holes(point: Point) {
    let material = &materials[point.material];
    if textureSample(textures[(*material).textures.x], repeating, point.uv).a < (*material).cut_off {
        discard;
    }
}
