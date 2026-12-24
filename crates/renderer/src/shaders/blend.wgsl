// Moves objects between two states of a game, so that a game with 30 ticks looks smooth in every frame.

struct Blend {
    count: u32,
    // 0 is the older state, 1 the newer one.
    share: f32,
}
var<immediate> blend: Blend;

// For each object 21 numbers: its place in the table, and twice where it is, as in the first 10 numbers of an object.
@group(0) @binding(0) var<storage, read> moves: array<u32>;
@group(0) @binding(1) var<storage, read_write> table: array<u32>;

struct Where {
    cell: vec3i,
    offset: vec3f,
    rotation: vec4f,
    scale: vec3f,
}

fn read_where(at: u32) -> Where {
    return Where(
        vec3i(low_half(moves[at]), high_half(moves[at]), low_half(moves[at + 1u])),
        bitcast<vec3f>(vec3u(moves[at + 2u], moves[at + 3u], moves[at + 4u])),
        unpack_rotation(moves[at + 5u], moves[at + 6u]),
        bitcast<vec3f>(vec3u(moves[at + 7u], moves[at + 8u], moves[at + 9u])),
    );
}

@compute @workgroup_size(64) fn blend_rows(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= blend.count {
        return;
    }
    let row = moves[id.x * 21u] * 12u;
    let first = id.x * 21u + 1u;
    let kept = table[row + 1u] & 0xffff0000u;
    if blend.share >= 1.0 {
        for (var n = 0u; n < 10u; n++) {
            table[row + n] = moves[first + 10u + n];
        }
        table[row + 1u] |= kept;
        return;
    }
    let a = read_where(first);
    let b = read_where(first + 10u);
    var offset = a.offset + from_eye(b.cell, b.offset, a.cell, a.offset) * blend.share;
    let shift = round(offset / CELL);
    offset -= shift * CELL;
    let cell = a.cell + vec3i(shift);
    // Both signs of a rotation mean the same. Take the short way.
    let other = select(b.rotation, -b.rotation, dot(a.rotation, b.rotation) < 0.0);
    let rotation = pack_rotation(normalize(mix(a.rotation, other, blend.share)));
    let scale = mix(a.scale, b.scale, blend.share);

    table[row] = (u32(cell.x) & 0xffffu) | (u32(cell.y) << 16u);
    table[row + 1u] = (u32(cell.z) & 0xffffu) | kept;
    table[row + 2u] = bitcast<u32>(offset.x);
    table[row + 3u] = bitcast<u32>(offset.y);
    table[row + 4u] = bitcast<u32>(offset.z);
    table[row + 5u] = rotation.x;
    table[row + 6u] = rotation.y;
    table[row + 7u] = bitcast<u32>(scale.x);
    table[row + 8u] = bitcast<u32>(scale.y);
    table[row + 9u] = bitcast<u32>(scale.z);
}
