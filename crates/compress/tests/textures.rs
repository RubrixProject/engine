//! Compressed textures, read back by a graphics card: the only judge of whether they are right.

#![allow(clippy::unwrap_used)]

use ::gpu::testing::shared;
use ::gpu::{
    Backend, Bind, ColourTarget, Cull, DrawSpec, Format, Frames, Gpu, Slot, Target, TextureSpec, Uses, VertexKind,
    Vertices,
};
use assets::{Image, Meaning, Texture};

const COPY: &str = "
    @group(0) @binding(0) var from_: texture_2d<f32>;
    @vertex fn corner(@location(0) place: vec4u) -> @builtin(position) vec4f {
        return vec4f(vec2f(place.xy) / 65535.0 * 4.0 - 1.0, 0.5, 1.0);
    }
    @fragment fn colour(@builtin(position) at: vec4f) -> @location(0) vec4f {
        return textureLoad(from_, vec2i(at.xy), 0);
    }
";

/// The pixels of one version of a texture, as the card sees them.
fn seen(gpu: &Gpu, texture: &Texture, level: u32) -> Vec<[u8; 4]> {
    let (width, height) = texture.level_size(level);
    let (format, out) = match texture.meaning() {
        Meaning::Colour => (Format::CompressedColourSrgb, Format::ColourSrgb),
        Meaning::Numbers => (Format::CompressedPlain, Format::Plain),
        Meaning::Normals => (Format::CompressedPair, Format::Plain),
    };
    // Cards want whole blocks for the largest version, so a small one lies in a texture that is large enough.
    let (wide, high) = (width.next_multiple_of(4), height.next_multiple_of(4));
    let source = gpu.texture(&TextureSpec::new("compressed", format, wide, high)).unwrap();
    let target = gpu.texture(&TextureSpec::new("plain", out, width, height).target()).unwrap();
    let shader = gpu.shader("copy", &[("copy.wgsl", COPY)]).unwrap();
    let layout = gpu.layout("copy", &[Slot::Texture]).unwrap();
    let pipeline = gpu
        .draw_pipeline(&DrawSpec {
            name: "copy",
            shader: &shader,
            vertex: "corner",
            fragment: Some("colour"),
            layouts: &[&layout],
            immediates: 0,
            vertices: &[Vertices { stride: 8, per_object: false, parts: &[(0, VertexKind::Wholes, 0)] }],
            colours: &[out],
            depth: None,
            samples: 1,
            cull: Cull::None,
            see_through: false,
        })
        .unwrap();
    let group = gpu.group("copy", &layout, &[Bind::Texture(&source)]).unwrap();
    let corners = gpu.buffer("corners", 24, Uses::VERTEX).unwrap();
    let mut frames = Frames::new(gpu).unwrap();
    let mut frame = frames.begin(gpu).unwrap();
    let places: [[u16; 4]; 3] = [[0; 4], [65535, 0, 0, 0], [0, 65535, 0, 0]];
    frame.upload(&corners, 0, bytemuck::cast_slice(&places)).unwrap();
    frame.upload_rows(&source, 0, 0..high / 4, texture.level(level)).unwrap();
    let colour = ColourTarget { texture: &target, layer: 0, clear: Some([0.0; 4]), resolve: None };
    let mut pass = frame.draw("copy", &Target { colour: Some(colour), depth: None }).unwrap();
    pass.pipeline(&pipeline);
    pass.group(0, &group);
    pass.vertices(0, &corners);
    pass.draw(0..3, 0..1);
    drop(pass);
    frame.submit().unwrap();
    bytemuck::pod_collect_to_vec(&gpu.read_texture(&target).unwrap())
}

/// Peak signal to noise in decibels, for the first few numbers of each pixel. 40 is very good, 30 is visibly worse.
fn quality(wanted: &Image, seen: &[[u8; 4]], numbers: usize) -> f64 {
    let pairs = wanted.pixels().iter().zip(seen).flat_map(|(a, b)| a[..numbers].iter().zip(&b[..numbers]));
    let sum: f64 = pairs.map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2)).sum();
    10.0 * (255.0 * 255.0 * (seen.len() * numbers) as f64 / sum.max(1e-9)).log10()
}

/// Every version of every kind of texture shows what the image showed.
fn cards_read_our_blocks(backend: Backend) {
    let gpu = shared(backend);
    // Soft colours, a hard edge, a hole, and sizes that are no whole blocks after the first version.
    let image = Image::paint(140, 76, |x, y| {
        let (u, v) = (x as f32 / 140.0, y as f32 / 76.0);
        let hole = (u - 0.7).hypot(v - 0.4) < 0.2;
        let soft = |phase: f32| (128.0 + 90.0 * (u * 7.0 + v * 4.0 + phase).sin()) as u8;
        let edge = if x > y * 2 { 40 } else { 0 };
        [soft(0.0), soft(1.0) / 2 + edge, soft(2.0) / 3, if hole { 0 } else { 255 }]
    })
    .unwrap();
    for (meaning, numbers) in [(Meaning::Colour, 4), (Meaning::Numbers, 3), (Meaning::Normals, 2)] {
        let texture = compress::texture(image.clone(), meaning, 0.0, 2048).unwrap();
        assert_eq!(texture.levels(), 8);
        for (level, wanted) in image.clone().versions(meaning, 0.0).iter().enumerate() {
            let seen = seen(&gpu, &texture, level as u32);
            let good = quality(wanted, &seen, numbers);
            // The smallest versions have a whole image in one block, so they are always worse.
            let enough = [48.0, 42.0, 36.0, 28.0].get(level).copied().unwrap_or(20.0);
            assert!(good > enough, "{meaning:?}, version {level}: only {good:.1} dB");
            if level < 4 {
                // The measure has to notice an image that is one pixel off.
                let moved: Vec<[u8; 4]> = seen[1..].iter().chain(&seen[..1]).copied().collect();
                assert!(quality(wanted, &moved, numbers) < good - 6.0, "{meaning:?}, version {level}");
            }
        }
    }
}

#[test]
fn warp() {
    cards_read_our_blocks(Backend::Warp);
}

mod gpu {
    use super::*;

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn dx12() {
        cards_read_our_blocks(Backend::Dx12);
    }

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn vulkan() {
        cards_read_our_blocks(Backend::Vulkan);
    }
}
