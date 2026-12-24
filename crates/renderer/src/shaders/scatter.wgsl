// Brings changed rows to their places in a table.

struct Scatter {
    // Number of rows, and numbers in each of them.
    count: u32,
    words: u32,
    // Where they begin in `changes`: first the places of all rows, then their content.
    first: u32,
}
var<immediate> scatter: Scatter;

@group(0) @binding(0) var<storage, read> changes: array<u32>;
@group(0) @binding(1) var<storage, read_write> table: array<u32>;

@compute @workgroup_size(64) fn scatter_rows(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= scatter.count {
        return;
    }
    let row = changes[scatter.first + id.x] * scatter.words;
    let content = scatter.first + scatter.count + id.x * scatter.words;
    for (var n = 0u; n < scatter.words; n++) {
        table[row + n] = changes[content + n];
    }
}
