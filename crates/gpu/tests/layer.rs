//! The layer around wgpu, on every backend: computing, drawing, reading back, and failing in words.

#![allow(clippy::unwrap_used)]

use ::gpu::testing::{alone, shared};
use ::gpu::{
    Backend, Bind, ColourTarget, ComputeSpec, Cull, DrawSpec, Edge, Error, Filter, Format, Frames, Gpu, MAX_TEXTURES,
    Settings, Slot, Target, TextureSpec, Uses, VertexKind, Vertices,
};

const DOUBLE: &str = "
    struct Numbers { count: u32, factor: u32 }
    var<immediate> numbers: Numbers;
    @group(0) @binding(0) var<storage, read> from_table: array<u32>;
    @group(0) @binding(1) var<storage, read_write> to_table: array<u32>;
    @compute @workgroup_size(64) fn multiply(@builtin(global_invocation_id) id: vec3u) {
        if id.x < numbers.count { to_table[id.x] = from_table[id.x] * numbers.factor; }
    }
";

fn computes(backend: Backend) {
    let gpu = shared(backend);
    let shader = gpu.shader("double", &[("double.wgsl", DOUBLE)]).unwrap();
    let layout = gpu.layout("tables", &[Slot::Read, Slot::Write]).unwrap();
    let pipeline = gpu
        .compute_pipeline(&ComputeSpec { shader: &shader, entry: "multiply", layouts: &[&layout], immediates: 8 })
        .unwrap();
    let numbers: Vec<u32> = (0..100_000).collect();
    let bytes = numbers.len() as u64 * 4;
    let from = gpu.buffer("from", bytes, Uses::TABLE).unwrap();
    let to = gpu.buffer("to", bytes, Uses::TABLE).unwrap();
    let group = gpu.group("tables", &layout, &[Bind::Buffer(&from), Bind::Buffer(&to)]).unwrap();

    let mut frames = Frames::new(&gpu).unwrap();
    let mut memory = 0;
    for round in 1..=12u32 {
        let mut frame = frames.begin(&gpu).unwrap();
        frame.upload(&from, 0, bytemuck::cast_slice(&numbers)).unwrap();
        let mut pass = frame.compute("multiply");
        pass.pipeline(&pipeline);
        pass.group(0, &group);
        pass.immediates(&[numbers.len() as u32, round]);
        pass.run((numbers.len() as u32).div_ceil(64), 1, 1);
        drop(pass);
        frame.read(&to, 4 * 1000..4 * 1001).unwrap();
        frame.submit().unwrap();
        if round == 6 {
            memory = frames.upload_memory();
        }
    }
    let all: Vec<u32> = bytemuck::pod_collect_to_vec(&gpu.read_buffer(&to, 0..bytes).unwrap());
    assert!(all.iter().zip(&numbers).all(|(a, b)| *a == b * 12));

    // Reports come in the order of the frames, with the numbers that were asked for.
    frames.finish(&gpu).unwrap();
    let mut seen = Vec::new();
    while let Some(done) = frames.next_finished() {
        let number: u32 = bytemuck::pod_read_unaligned(done.read(0));
        assert_eq!(u64::from(number), done.number * 1000);
        if gpu.has_timestamps() {
            assert_eq!(done.passes[0].0, "multiply");
            assert!(done.passes[0].1 > 0.0 && done.passes[0].1 < 1000.0, "{:?}", done.passes);
        }
        seen.push(done.number);
    }
    assert!(seen.is_sorted() && seen.last() == Some(&12), "{seen:?}");
    // Memory for uploads is used again, and can be given back.
    assert!(memory > 0 && frames.upload_memory() == memory, "{memory} became {}", frames.upload_memory());
    frames.trim();
    assert_eq!(frames.upload_memory(), 0);
}

const TRIANGLE: &str = "
    struct Corner { @builtin(position) place: vec4f, @location(0) @interpolate(flat) number: u32 }
    @vertex fn corner(@location(0) place: vec4u, @location(1) number: u32) -> Corner {
        return Corner(vec4f(vec2f(place.xy) / 65535.0 * 2.0 - 1.0, 0.5, 1.0), number);
    }
    @fragment fn colour(corner: Corner) -> @location(0) vec4f {
        return vec4f(0.5, f32(corner.number) / 255.0, 0.0, 1.0);
    }
";

/// The number of an object must arrive through a vertex buffer, also when the draw does not begin at object 0. With
/// `instance_index` this gives another number on DX12, without any error (D-0010).
fn draws(backend: Backend) {
    let gpu = shared(backend);
    let shader = gpu.shader("triangle", &[("triangle.wgsl", TRIANGLE)]).unwrap();
    let pipeline = gpu
        .draw_pipeline(&DrawSpec {
            name: "triangle",
            shader: &shader,
            vertex: "corner",
            fragment: Some("colour"),
            layouts: &[],
            immediates: 0,
            vertices: &[
                Vertices { stride: 8, per_object: false, parts: &[(0, VertexKind::Wholes, 0)] },
                Vertices { stride: 4, per_object: true, parts: &[(1, VertexKind::Whole, 0)] },
            ],
            colours: &[Format::ColourSrgb],
            depth: None,
            samples: 1,
            cull: Cull::Back,
            see_through: false,
        })
        .unwrap();
    let corners = gpu.buffer("corners", 32, Uses::VERTEX).unwrap();
    let numbers = gpu.buffer("numbers", 400, Uses::VERTEX).unwrap();
    let indices = gpu.buffer("indices", 8, Uses::INDEX).unwrap();
    let arguments = gpu.buffer("arguments", 20, Uses::ARGUMENTS).unwrap();
    let picture = gpu.texture(&TextureSpec::new("picture", Format::ColourSrgb, 65, 33).target()).unwrap();

    let mut frames = Frames::new(&gpu).unwrap();
    let mut frame = frames.begin(&gpu).unwrap();
    // The lower left half of the picture, counted against the clock as seen by the viewer.
    let places: [[u16; 4]; 4] = [[0; 4], [0; 4], [65535, 0, 0, 0], [0, 65535, 0, 0]];
    frame.upload(&corners, 0, bytemuck::cast_slice(&places)).unwrap();
    frame.upload(&numbers, 0, bytemuck::cast_slice(&(0..100u32).collect::<Vec<_>>())).unwrap();
    frame.upload(&indices, 0, bytemuck::cast_slice(&[0u16, 1, 2, 0])).unwrap();
    frame.upload(&arguments, 0, bytemuck::cast_slice(&[3u32, 1, 0, 1, 42])).unwrap();
    let colour = ColourTarget { texture: &picture, layer: 0, clear: Some([0.0, 0.0, 1.0, 1.0]), resolve: None };
    let mut pass = frame.draw("triangle", &Target { colour: Some(colour), depth: None }).unwrap();
    pass.pipeline(&pipeline);
    pass.vertices(0, &corners);
    pass.vertices(1, &numbers);
    pass.indices(&indices);
    pass.draw_many(&arguments, 0, 1);
    drop(pass);
    frame.submit().unwrap();

    let pixels = gpu.read_texture(&picture).unwrap();
    assert_eq!(pixels.len(), 65 * 33 * 4);
    let at = |x: usize, y: usize| &pixels[(y * 65 + x) * 4..][..4];
    // sRGB: half of the light is the code 188, and 42/255 of it is the code 113.
    assert_eq!(at(3, 30), [188, 113, 0, 255], "lower left is inside, drawn as object 42");
    assert_eq!(at(60, 3), [0, 0, 255, 255], "upper right is outside");
}

const CHOOSE: &str = "
    enable wgpu_binding_array;
    @group(0) @binding(0) var textures: binding_array<texture_2d<f32>, 2048>;
    @group(0) @binding(1) var smooth_: sampler;
    @vertex fn corner(@location(0) place: vec4u) -> @builtin(position) vec4f {
        return vec4f(vec2f(place.xy) / 65535.0 * 4.0 - 1.0, 0.5, 1.0);
    }
    @fragment fn colour(@builtin(position) at: vec4f) -> @location(0) vec4f {
        return textureSampleLevel(textures[u32(at.x)], smooth_, vec2f(0.3, 0.6), 1.0);
    }
";

/// Every pixel chooses its own texture. The group has room for many more than there are.
fn chooses_textures(backend: Backend) {
    let gpu = shared(backend);
    let shader = gpu.shader("choose", &[("choose.wgsl", CHOOSE)]).unwrap();
    let layout = gpu.layout("textures", &[Slot::Textures(MAX_TEXTURES), Slot::Sampler]).unwrap();
    let pipeline = gpu
        .draw_pipeline(&DrawSpec {
            name: "choose",
            shader: &shader,
            vertex: "corner",
            fragment: Some("colour"),
            layouts: &[&layout],
            immediates: 0,
            vertices: &[Vertices { stride: 8, per_object: false, parts: &[(0, VertexKind::Wholes, 0)] }],
            colours: &[Format::Plain],
            depth: None,
            samples: 1,
            cull: Cull::None,
            see_through: false,
        })
        .unwrap();
    let mut frames = Frames::new(&gpu).unwrap();
    let mut frame = frames.begin(&gpu).unwrap();
    // Version 1 of each texture has another colour than version 0, so the right one must arrive.
    let mut textures = Vec::new();
    for n in 0..6u8 {
        let format = [Format::Plain, Format::ColourSrgb, Format::CompressedPair][usize::from(n) % 3];
        let spec = TextureSpec { levels: 2, ..TextureSpec::new("one of many", format, 8, 8) };
        let texture = gpu.texture(&spec).unwrap();
        for level in 0..2 {
            let (row, rows) = format.rows(8 >> level, 8 >> level);
            let code = if level == 1 { n * 40 + 10 } else { 0 };
            let bytes: Vec<u8> = if format == Format::CompressedPair {
                // Two ends of a scale and 16 times the number of a step on it, for red and then for green.
                (0..row / 16 * rows)
                    .flat_map(|_| [code, code, 0, 0, 0, 0, 0, 0, 255 - code, 0, 0, 0, 0, 0, 0, 0])
                    .collect()
            } else {
                (0..row / 4 * rows).flat_map(|_| [code, 255 - code, 0, 255]).collect()
            };
            // In two parts, as a large texture would arrive.
            let half = rows.div_ceil(2);
            frame.upload_rows(&texture, level, 0..half, &bytes[..(row * half) as usize]).unwrap();
            if half < rows {
                frame.upload_rows(&texture, level, half..rows, &bytes[(row * half) as usize..]).unwrap();
            }
        }
        assert!(frame.upload_rows(&texture, 2, 0..1, &[0; 16]).is_err(), "there is no third version");
        textures.push(texture);
    }
    let all: Vec<&::gpu::Texture> = textures.iter().collect();
    let sampler = gpu.sampler("smooth", Filter::Smooth(8), Edge::Repeat).unwrap();
    let group = gpu.group("textures", &layout, &[Bind::Textures(&all), Bind::Sampler(&sampler)]).unwrap();
    let corners = gpu.buffer("corners", 24, Uses::VERTEX).unwrap();
    frame.upload(&corners, 0, bytemuck::cast_slice(&[[0u16; 4], [65535, 0, 0, 0], [0, 65535, 0, 0]])).unwrap();
    let picture = gpu.texture(&TextureSpec::new("picture", Format::Plain, 6, 1).target()).unwrap();
    let colour = ColourTarget { texture: &picture, layer: 0, clear: None, resolve: None };
    let mut pass = frame.draw("choose", &Target { colour: Some(colour), depth: None }).unwrap();
    pass.pipeline(&pipeline);
    pass.group(0, &group);
    pass.vertices(0, &corners);
    pass.draw(0..3, 0..1);
    drop(pass);
    frame.submit().unwrap();
    let pixels = gpu.read_texture(&picture).unwrap();
    for (n, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let code = n as f32 * 40.0 + 10.0;
        // The card turns sRGB codes into light on its own.
        let light = |c: f32| if n % 3 == 1 { ((c / 255.0 + 0.055) / 1.055).powf(2.4) * 255.0 } else { c };
        let wanted = [light(code), light(255.0 - code)].map(|v| v.round() as u8);
        let near = |a: u8, b: u8| a.abs_diff(b) <= 1;
        assert!(near(pixel[0], wanted[0]) && near(pixel[1], wanted[1]), "texture {n}: {pixel:?} instead of {wanted:?}");
    }
}

fn fails_in_words(backend: Backend) {
    let gpu = shared(backend);
    // A wrong shader: the message names the part and the line in that part.
    let parts = [("first.wgsl", "const A = 1;\n"), ("second.wgsl", "const B = 2;\nfn wrong() { let x = nothing; }\n")];
    let Err(error) = gpu.shader("broken", &parts) else { panic!("the shader was accepted") };
    let Error::Shader { file, line, message } = &error else { panic!("{error}") };
    assert_eq!((file.as_str(), *line), ("second.wgsl", 2), "{error}");
    assert!(message.contains("nothing"), "{error}");

    // Too large, and outside of what exists.
    assert!(matches!(gpu.buffer("huge", 1 << 40, Uses::TABLE), Err(Error::Invalid { .. })));
    let small = gpu.buffer("small", 16, Uses::TABLE).unwrap();
    assert!(gpu.read_buffer(&small, 0..20).is_err());
    let mut frames = Frames::new(&gpu).unwrap();
    let mut frame = frames.begin(&gpu).unwrap();
    assert!(frame.upload(&small, 12, &[0; 8]).is_err());
    drop(frame);
    // After all these errors the card still works.
    let mut frame = frames.begin(&gpu).unwrap();
    frame.upload(&small, 0, &[7; 16]).unwrap();
    frame.submit().unwrap();
    assert_eq!(gpu.read_buffer(&small, 0..16).unwrap(), [7; 16]);
}

#[test]
fn warp_computes() {
    computes(Backend::Warp);
}
#[test]
fn warp_draws() {
    draws(Backend::Warp);
}
#[test]
fn warp_chooses_textures() {
    chooses_textures(Backend::Warp);
}
#[test]
fn warp_fails_in_words() {
    fails_in_words(Backend::Warp);
}

/// DX12 takes memory for groups in advance. When it is used up, wgpu gives up the whole card. We say no before that.
#[test]
fn warp_says_when_there_are_too_many_groups() {
    let gpu = alone(&Settings { texture_groups: 2, ..Settings::new(Backend::Warp) });
    let layout = gpu.layout("textures", &[Slot::Textures(MAX_TEXTURES), Slot::Sampler]).unwrap();
    let texture = gpu.texture(&TextureSpec::new("only one", Format::Plain, 1, 1)).unwrap();
    let sampler = gpu.sampler("smooth", Filter::Smooth(8), Edge::Repeat).unwrap();
    let group = || gpu.group("textures", &layout, &[Bind::Textures(&[&texture]), Bind::Sampler(&sampler)]);
    let two = || [group().unwrap(), group().unwrap()];
    let both = two();
    let Err(error) = group() else { panic!("there was room for a third group") };
    assert!(error.to_string().contains("2 groups with textures exist"), "{error}");
    drop(both);
    // What is gone makes room again, any number of times.
    (0..20).for_each(|_| drop(two()));
}

#[test]
fn an_unknown_backend_or_card_is_an_error_that_names_what_exists() {
    let error = "metal".parse::<Backend>().unwrap_err().to_string();
    assert!(error.contains("dx12, vulkan and warp"), "{error}");
    let settings = Settings { card: Some("No Such Card".to_owned()), ..Settings::new(Backend::Warp) };
    let Err(error) = Gpu::open(&settings) else { panic!("a card that does not exist was opened") };
    let known = &::gpu::cards(Backend::Warp)[0].name;
    assert!(error.to_string().contains(known.as_str()), "{error}");
}

mod gpu {
    use super::*;

    #[test]
    #[ignore = "needs a graphics card"]
    fn cards_compute() {
        computes(Backend::Dx12);
        computes(Backend::Vulkan);
    }
    #[test]
    #[ignore = "needs a graphics card"]
    fn cards_draw() {
        draws(Backend::Dx12);
        draws(Backend::Vulkan);
    }
    #[test]
    #[ignore = "needs a graphics card"]
    fn cards_choose_textures() {
        chooses_textures(Backend::Dx12);
        chooses_textures(Backend::Vulkan);
    }
    #[test]
    #[ignore = "needs a graphics card"]
    fn cards_fail_in_words() {
        fails_in_words(Backend::Dx12);
        fails_in_words(Backend::Vulkan);
    }
    #[test]
    #[ignore = "needs a graphics card"]
    fn windows_counts_our_memory_on_the_card() {
        for backend in [Backend::Dx12, Backend::Vulkan] {
            let gpu = alone(&Settings::new(backend));
            let before = gpu.memory().expect("Windows knows").on_card;
            let table = gpu.buffer("table", 64 << 20, Uses::TABLE).unwrap();
            let mut frames = Frames::new(&gpu).unwrap();
            let mut frame = frames.begin(&gpu).unwrap();
            frame.clear(&table, 0..table.size()).unwrap();
            frame.submit().unwrap();
            frames.finish(&gpu).unwrap();
            let after = gpu.memory().expect("Windows knows").on_card;
            let grown = after.saturating_sub(before) >> 20;
            assert!((60..100).contains(&grown), "{backend}: 64 MB more became {grown} MB");
        }
    }
}
