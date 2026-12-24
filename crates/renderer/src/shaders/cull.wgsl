// Decides on the card what each view sees, and in which level of detail.
//
// Objects lie in chunks of 64 places with one mesh each. Chunks are sorted by mesh, and the number of a chunk in this
// order is its rank. The result for a view is a list of object numbers, sorted by level, then by rank, then by place.
// So everything that is drawn together lies next to each other, and the same scene always gives the same list: no
// step depends on which part of the card is faster.
//
//   look_at_chunks    which chunks can be seen at all                       -> list, counts
//   look_at_objects   level of each object in those chunks                  -> codes, counts
//   add_in_blocks     running sums over 256 ranks, for each level           -> within, sums
//   add_blocks        running sums over the blocks                          -> sums, stats
//   write_objects     writes the numbers of visible objects to their places -> visible
//   write_draws       where each draw begins and how long it is             -> draws, stats

const TOO_SMALL = 7u;
const LEVELS = 8u;
const TOO_MUCH = 8u;
const UNSEEN = 15u;
// What the objects of one view may cover together, in 1024ths of the picture. Each one counts with the circle around
// it. More is not drawn: a game with a few thousand huge things would keep the card busy for seconds, and Windows then
// takes the card away from every program.
const MOST = 262144u;
const BLOCK = 256u;
// Workgroups in one line. The card allows 65,535, and there may be more.
const LINE = 1024u;

struct Sizes {
    ranks: u32,
    // Places in the table of objects.
    slots: u32,
    // Rows in the table of draws.
    draws: u32,
}
var<immediate> sizes: Sizes;

struct Chunk {
    cell: vec3i,
    mesh: u32,
    alive: vec2u,
    centre: vec3f,
    // Less than 0 if its objects move, so that nobody knows where they are.
    radius: f32,
    // Radius of the largest object.
    largest: f32,
}

struct Work {
    // Arguments for the steps that run once for each chunk in the list.
    x: atomic<u32>,
    y: atomic<u32>,
    z: u32,
    count: atomic<u32>,
}
struct WorkDone {
    x: u32,
    y: u32,
    z: u32,
    count: u32,
}

@group(0) @binding(0) var<uniform> views: array<View, 16>;
@group(0) @binding(1) var<storage, read> objects: array<vec4u>;
@group(0) @binding(2) var<storage, read> meshes: array<MeshRow>;
@group(0) @binding(3) var<storage, read> chunks: array<vec4u>;
@group(0) @binding(4) var<storage, read> ranks: array<u32>;
@group(0) @binding(5) var<storage, read> rows: array<DrawRow>;

// Rank and view (the upper 4 bits) of each chunk that somebody sees.
@group(1) @binding(0) var<storage, read_write> list: array<u32>;
// The level of each object in 4 bits, 8 numbers for each chunk.
@group(1) @binding(1) var<storage, read_write> codes: array<u32>;
// Objects in each level, 8 bits for each.
@group(1) @binding(2) var<storage, read_write> counts: array<vec2u>;
// Objects in lower ranks of the same block, 16 bits for each level.
@group(1) @binding(3) var<storage, read_write> within: array<vec4u>;
// For each block 8 numbers: objects in lower blocks. Behind the blocks: where each level begins, and how long it is.
@group(1) @binding(4) var<storage, read_write> sums: array<u32>;
@group(1) @binding(5) var<storage, read_write> visible: array<u32>;
@group(1) @binding(6) var<storage, read_write> draws: array<u32>;
// 16 numbers for each view: objects in each level, triangles, what objects want to cover in 1024ths of the picture, and
// how many were left out because that was too much.
@group(1) @binding(7) var<storage, read_write> stats: array<atomic<u32>>;

@group(2) @binding(0) var<storage, read_write> work: Work;
@group(2) @binding(0) var<storage, read> work_done: WorkDone;

fn read_chunk(number: u32) -> Chunk {
    let a = chunks[number * 3u];
    let b = chunks[number * 3u + 1u];
    let c = chunks[number * 3u + 2u];
    return Chunk(vec3i(low_half(a.x), high_half(a.x), low_half(a.y)), a.y >> 16u, a.zw, bitcast<vec3f>(b.xyz), bitcast<f32>(b.w), bitcast<f32>(c.x));
}

// Pixels that a metre covers at the closest point of a sphere.
fn pixels(view: u32, centre: vec3f, radius: f32) -> f32 {
    let distance = max(length(centre) - radius, views[view].near);
    return views[view].pixels / mix(1.0, distance, views[view].perspective);
}

@compute @workgroup_size(64) fn look_at_chunks(@builtin(global_invocation_id) id: vec3u) {
    let rank = id.y * LINE * 64u + id.x;
    let view = id.z;
    if rank >= sizes.ranks {
        return;
    }
    if rank == 0u {
        atomicStore(&stats[view * 16u + 9u], 0u);
        atomicStore(&stats[view * 16u + 10u], 0u);
    }
    let chunk = read_chunk(ranks[rank]);
    var seen = any(chunk.alive != vec2u(0u));
    var count = vec2u(0u);
    if seen && chunk.radius >= 0.0 {
        let centre = from_eye(chunk.cell, chunk.centre, views[view].eye_cell, views[view].eye);
        for (var n = 0u; n < 6u; n++) {
            let plane = views[view].planes[n];
            seen = seen && dot(plane.xyz, centre) + plane.w >= -chunk.radius;
        }
        if seen && chunk.largest * pixels(view, centre, chunk.radius) < views[view].smallest {
            // Nothing in it is large enough to be seen.
            seen = false;
            count.y = (countOneBits(chunk.alive.x) + countOneBits(chunk.alive.y)) << 24u;
        }
    }
    counts[view * sizes.ranks + rank] = count;
    if seen {
        let n = atomicAdd(&work.count, 1u);
        list[n] = rank | (view << 28u);
        atomicMax(&work.x, min(n + 1u, LINE));
        atomicMax(&work.y, n / LINE + 1u);
    }
}

// The level of one object, or TOO_SMALL, TOO_MUCH or UNSEEN.
fn look_at(view: u32, object: Object) -> u32 {
    let mesh = &meshes[object.mesh];
    let centre = from_eye(object.cell, object.offset, views[view].eye_cell, views[view].eye) + turn(object.rotation, (*mesh).centre * object.scale);
    let half = (*mesh).half * object.scale;
    let back = vec4f(-object.rotation.xyz, object.rotation.w);
    for (var n = 0u; n < 6u; n++) {
        let plane = views[view].planes[n];
        if dot(plane.xyz, centre) + plane.w < -dot(abs(turn(back, plane.xyz)), half) {
            return UNSEEN;
        }
    }
    let larger = max(object.scale.x, max(object.scale.y, object.scale.z));
    let radius = (*mesh).radius * larger;
    let metre = pixels(view, centre, radius);
    if radius * metre < views[view].smallest {
        return TOO_SMALL;
    }
    // Small ones count nothing. Even with a million of them, that would not be too much.
    let share = u32(min(3.1416 * (radius * metre) * (radius * metre) * views[view].pixel, 1.0) * 1024.0);
    if share > 0u && atomicAdd(&stats[view * 16u + 9u], share) >= MOST {
        atomicAdd(&stats[view * 16u + 10u], 1u);
        return TOO_MUCH;
    }
    var level = (*mesh).levels - 1u;
    while level > 0u && (*mesh).errors[level >> 2u][level & 3u] * larger * metre > views[view].detail {
        level--;
    }
    return level;
}

var<workgroup> levels: array<atomic<u32>, 8>;
var<workgroup> count_low: atomic<u32>;
var<workgroup> count_high: atomic<u32>;

@compute @workgroup_size(64) fn look_at_objects(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) place: u32) {
    let n = group.y * LINE + group.x;
    let exists = n < work_done.count;
    let entry = list[n];
    let rank = entry & 0x0fffffffu;
    let view = entry >> 28u;
    if exists {
        let number = ranks[rank];
        let chunk = read_chunk(number);
        let slot = (number * 64u + place) * 3u;
        var level = UNSEEN;
        if ((chunk.alive[place >> 5u] >> (place & 31u)) & 1u) == 1u {
            level = look_at(view, unpack_object(objects[slot], objects[slot + 1u], objects[slot + 2u]));
        }
        atomicOr(&levels[place >> 3u], level << (4u * (place & 7u)));
        if level < 4u {
            atomicAdd(&count_low, 1u << (8u * level));
        } else if level < LEVELS {
            atomicAdd(&count_high, 1u << (8u * (level - 4u)));
        }
    }
    workgroupBarrier();
    if exists && place < 8u {
        codes[(view * sizes.ranks + rank) * 8u + place] = atomicLoad(&levels[place]);
    }
    if exists && place == 0u {
        counts[view * sizes.ranks + rank] = vec2u(atomicLoad(&count_low), atomicLoad(&count_high));
    }
}

fn blocks() -> u32 {
    return (sizes.ranks + BLOCK - 1u) / BLOCK;
}
// Where the numbers of a view begin in `sums`.
fn sums_of(view: u32) -> u32 {
    return view * (blocks() + 2u) * LEVELS;
}

var<workgroup> running: array<vec4u, 256>;

@compute @workgroup_size(256) fn add_in_blocks(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) place: u32) {
    let view = group.z;
    let rank = group.x * BLOCK + place;
    var own = vec4u(0u);
    if rank < sizes.ranks {
        let count = counts[view * sizes.ranks + rank];
        let even = count & vec2u(0x00ff00ffu);
        let odd = (count >> vec2u(8u)) & vec2u(0x00ff00ffu);
        // Two levels in each number: 0 and 1, 2 and 3, 4 and 5, 6 and 7.
        own = vec4u(
            (even.x & 0xffffu) | (odd.x << 16u),
            (even.x >> 16u) | (odd.x & 0xffff0000u),
            (even.y & 0xffffu) | (odd.y << 16u),
            (even.y >> 16u) | (odd.y & 0xffff0000u),
        );
    }
    running[place] = own;
    // The upper half of each pair of halves adds the end of the lower one. Eight times, with halves twice as long.
    for (var step = 0u; step < 8u; step++) {
        workgroupBarrier();
        if ((place >> step) & 1u) == 1u {
            running[place] += running[((place >> step) << step) - 1u];
        }
    }
    workgroupBarrier();
    if rank < sizes.ranks {
        within[view * sizes.ranks + rank] = running[place] - own;
    }
    if place < LEVELS {
        let both = running[BLOCK - 1u][place >> 1u];
        sums[sums_of(view) + group.x * LEVELS + place] = select(both & 0xffffu, both >> 16u, (place & 1u) == 1u);
    }
}

@compute @workgroup_size(8) fn add_blocks(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) level: u32) {
    let view = group.x;
    let first = sums_of(view);
    var sum = 0u;
    for (var block = 0u; block < blocks(); block++) {
        let at = first + block * LEVELS + level;
        let own = sums[at];
        sums[at] = sum;
        sum += own;
    }
    totals[level] = sum;
    workgroupBarrier();
    var begin = 0u;
    for (var n = 0u; n < level; n++) {
        begin += totals[n];
    }
    sums[first + blocks() * LEVELS + level] = begin;
    sums[first + (blocks() + 1u) * LEVELS + level] = sum;
    atomicStore(&stats[view * 16u + level], sum);
    if level == 0u {
        atomicStore(&stats[view * 16u + 8u], 0u);
    }
}
var<workgroup> totals: array<u32, 8>;

// How many visible objects of a view come before this level of this rank.
fn before(view: u32, level: u32, rank: u32) -> u32 {
    let first = sums_of(view);
    let begin = sums[first + blocks() * LEVELS + level];
    if rank >= sizes.ranks {
        return begin + sums[first + (blocks() + 1u) * LEVELS + level];
    }
    let both = within[view * sizes.ranks + rank][level >> 1u];
    return begin + sums[first + rank / BLOCK * LEVELS + level] + select(both & 0xffffu, both >> 16u, (level & 1u) == 1u);
}

@compute @workgroup_size(64) fn write_objects(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) place: u32) {
    let n = group.y * LINE + group.x;
    if n >= work_done.count {
        return;
    }
    let rank = list[n] & 0x0fffffffu;
    let view = list[n] >> 28u;
    let first = (view * sizes.ranks + rank) * 8u;
    let own = (codes[first + (place >> 3u)] >> (4u * (place & 7u))) & 15u;
    if own >= TOO_SMALL {
        return;
    }
    // Objects of the same level at lower places of this chunk. A group of 4 bits becomes 0 where the level is equal.
    var equal = 0u;
    for (var word = 0u; word <= (place >> 3u); word++) {
        let differs = codes[first + word] ^ (own * 0x11111111u);
        let marks = (differs | (differs >> 1u) | (differs >> 2u) | (differs >> 3u)) & 0x11111111u;
        let length = min(place - word * 8u, 8u);
        let lower = select((1u << (4u * length)) - 1u, 0xffffffffu, length == 8u);
        equal += length - countOneBits(marks & lower);
    }
    visible[view * sizes.slots + before(view, own, rank) + equal] = ranks[rank] * 64u + place;
}

@compute @workgroup_size(64) fn write_draws(@builtin(global_invocation_id) id: vec3u) {
    let view = id.y;
    if id.x >= sizes.draws {
        return;
    }
    let row = rows[id.x];
    let first = before(view, row.level, row.ranks.x);
    // Never more than there are places. If something above goes wrong, billions of copies would block the card.
    let count = min(before(view, row.level, row.ranks.y) - first, (row.ranks.y - row.ranks.x) * 64u);
    let at = (view * sizes.draws + id.x) * 5u;
    draws[at] = row.count;
    draws[at + 1u] = count;
    draws[at + 2u] = row.first;
    draws[at + 3u] = bitcast<u32>(row.base);
    draws[at + 4u] = view * sizes.slots + first;
    atomicAdd(&stats[view * 16u + 8u], count * (row.count / 3u));
}
