// How things are stored on the card, and how to read them. Used by all other shaders.

const CELL = 1024.0;

// One object, 12 numbers of 32 bits in three blocks:
//   0  cell x (low half) and y (high half), signed
//   1  cell z (low half), signed, and number of the mesh (high half)
//   2  metres from the middle of the cell: x, y, z in 2, 3 and 4
//   5  rotation in 5 and 6: three of four parts with 20 bits, see unpack_rotation
//   7  scale: x, y, z in 7, 8 and 9
//  10  number of the material (low half), marks (high half)
//  11  colour as sRGB codes: red, green, blue, and one byte that is free
struct Object {
    cell: vec3i,
    mesh: u32,
    offset: vec3f,
    rotation: vec4f,
    scale: vec3f,
    material: u32,
    colour: vec3f,
}

fn low_half(v: u32) -> i32 { return i32(v << 16u) >> 16u; }
fn high_half(v: u32) -> i32 { return i32(v) >> 16u; }

fn unpack_rotation(low: u32, high: u32) -> vec4f {
    let whole = vec3i(i32(low << 12u) >> 12u, i32(((low >> 20u) | (high << 12u)) << 12u) >> 12u, i32((high >> 8u) << 12u) >> 12u);
    let v = vec3f(whole) * (0.70710678 / 524287.0);
    let last = sqrt(max(0.0, 1.0 - dot(v, v)));
    let largest = (high >> 28u) & 3u;
    return vec4f(
        select(v.x, last, largest == 0u),
        select(select(v.y, last, largest == 1u), v.x, largest == 0u),
        select(select(v.y, last, largest == 2u), v.z, largest == 3u),
        select(v.z, last, largest == 3u),
    );
}

// The way back. See `pack_rotation` in record.rs.
fn pack_rotation(q: vec4f) -> vec2u {
    let size = abs(q);
    let most = max(max(size.x, size.y), max(size.z, size.w));
    var largest = 3u;
    var rest = q.xyz;
    var last = q.w;
    if size.x == most {
        largest = 0u;
        rest = q.yzw;
        last = q.x;
    } else if size.y == most {
        largest = 1u;
        rest = q.xzw;
        last = q.y;
    } else if size.z == most {
        largest = 2u;
        rest = q.xyw;
        last = q.z;
    }
    rest = select(rest, -rest, last < 0.0);
    let whole = vec3u(vec3i(clamp(round(rest * (1.41421356 * 524287.0)), vec3f(-524287.0), vec3f(524287.0)))) & vec3u(0xfffffu);
    return vec2u(whole.x | (whole.y << 20u), (whole.y >> 12u) | (whole.z << 8u) | (largest << 28u));
}

fn unpack_object(a: vec4u, b: vec4u, c: vec4u) -> Object {
    return Object(
        vec3i(low_half(a.x), high_half(a.x), low_half(a.y)),
        a.y >> 16u,
        vec3f(bitcast<f32>(a.z), bitcast<f32>(a.w), bitcast<f32>(b.x)),
        unpack_rotation(b.y, b.z),
        vec3f(bitcast<f32>(b.w), bitcast<f32>(c.x), bitcast<f32>(c.y)),
        c.z & 0xffffu,
        light(unpack4x8unorm(c.w).rgb),
    );
}

// From the codes of a colour picker to light.
fn light(code: vec3f) -> vec3f {
    return select(pow((code + 0.055) / 1.055, vec3f(2.4)), code / 12.92, code <= vec3f(0.04045));
}

fn turn(q: vec4f, v: vec3f) -> vec3f {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

// Metres from the eye. Subtracts cells and offsets separately, so nothing is lost far away from the origin.
fn from_eye(cell: vec3i, offset: vec3f, eye_cell: vec3i, eye: vec3f) -> vec3f {
    return vec3f(cell - eye_cell) * CELL + (offset - eye);
}

// A direction that was folded into a square.
fn unfold(folded: vec2f) -> vec3f {
    let n = vec3f(folded, 1.0 - abs(folded.x) - abs(folded.y));
    let below = max(-n.z, 0.0);
    return normalize(vec3f(n.xy + select(vec2f(below), vec2f(-below), n.xy >= vec2f(0.0)), n.z));
}
