//! Compresses images into textures that graphics cards read directly: BC7, and BC5 for directions. For tools, and for
//! scenes that paint their own textures. Players and servers get finished ones.

use assets::{Error, Image, Meaning, Packing, Texture};
use intel_tex_2::{RgSurface, RgbaSurface, bc5, bc7};

/// A size that a texture may have: at most `largest`, and whole blocks.
fn fitting(width: u32, height: u32, largest: u32) -> (u32, u32) {
    let mut halves = 0;
    while (width.max(height) >> halves) > largest.clamp(4, Texture::MAX_SIDE) {
        halves += 1;
    }
    let side = |pixels: u32| ((pixels >> halves).max(1).next_multiple_of(4)).min(Texture::MAX_SIDE);
    (side(width), side(height))
}

/// Makes a texture with all smaller versions, compressed to a quarter of its size. Images with a side longer than
/// `largest` pixels become smaller. `cut_off` is that of the material, see [`Image::versions`].
pub fn texture(image: Image, meaning: Meaning, cut_off: f32, largest: u32) -> Result<Texture, Error> {
    let (width, height) = fitting(image.width(), image.height(), largest);
    let image = image.resized(width, height, meaning);
    let versions = image.versions(meaning, cut_off);
    let mut bytes = Vec::new();
    for version in &versions {
        compress(version, meaning, &mut bytes);
    }
    Texture::new(meaning, Packing::Blocks, width, height, versions.len() as u32, bytes)
}

/// Adds the blocks of one image to `out`, on all processors.
fn compress(image: &Image, meaning: Meaning, out: &mut Vec<u8>) {
    let (across, down) = (image.width().div_ceil(4) as usize, image.height().div_ceil(4) as usize);
    let (wide, high) = (image.width() as usize, image.height() as usize);
    let opaque = image.pixels().iter().all(|p| p[3] == 255);
    let start = out.len();
    out.resize(start + across * down * 16, 0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    // Each thread gets some whole rows of blocks. Small images are not worth a thread.
    let rows = down.div_ceil(threads).max(16);
    std::thread::scope(|scope| {
        for (n, blocks) in out[start..].chunks_mut(rows * across * 16).enumerate() {
            let mut work = move || {
                let (first, rows) = (n * rows, blocks.len() / (across * 16));
                // Whole blocks: pixels at the edge repeat.
                let pixels = (0..rows * 4).flat_map(|y| {
                    let row = ((first * 4 + y).min(high - 1)) * wide;
                    (0..across * 4).map(move |x| image.pixels()[row + x.min(wide - 1)])
                });
                let (width, height) = (across as u32 * 4, rows as u32 * 4);
                if meaning == Meaning::Normals {
                    let data: Vec<u8> = pixels.flat_map(|p| [p[0], p[1]]).collect();
                    let surface = RgSurface { data: &data, width, height, stride: width * 2 };
                    bc5::compress_blocks_into(&surface, blocks);
                } else {
                    let data: Vec<u8> = pixels.flatten().collect();
                    let surface = RgbaSurface { data: &data, width, height, stride: width * 4 };
                    // A quarter of the time of the setting "basic", and only 0.8 dB worse.
                    let settings = if opaque { bc7::opaque_very_fast_settings() } else { bc7::alpha_fast_settings() };
                    bc7::compress_blocks_into(&settings, &surface, blocks);
                }
            };
            if rows >= down { work() } else { drop(scope.spawn(work)) }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_become_whole_blocks() {
        assert_eq!(fitting(2048, 1024, 2048), (2048, 1024));
        assert_eq!(fitting(4096, 1024, 2048), (2048, 512));
        assert_eq!(fitting(8192, 8192, 1024), (1024, 1024));
        assert_eq!(fitting(1000, 3, 2048), (1000, 4));
        assert_eq!(fitting(1, 8191, 512), (4, 512));
        assert_eq!(fitting(300, 200, 0), (4, 4));
    }

    #[test]
    fn every_block_is_filled() {
        // Large enough for several threads, and with an edge that is no whole block.
        for (width, height) in [(520, 301), (1, 1), (4, 4), (3, 70)] {
            let image = Image::paint(width, height, |x, y| [x as u8, y as u8, 90, 255]).unwrap();
            for meaning in [Meaning::Colour, Meaning::Numbers, Meaning::Normals] {
                let texture = texture(image.clone(), meaning, 0.0, 2048).unwrap();
                assert_eq!(
                    (texture.width(), texture.height()),
                    (width.next_multiple_of(4), height.next_multiple_of(4))
                );
                assert_eq!(texture.packing(), Packing::Blocks);
                for level in 0..texture.levels() {
                    // A block of zeros is not something that either format would write for these colours.
                    assert!(texture.level(level).as_chunks::<16>().0.iter().all(|block| *block != [0; 16]));
                }
            }
        }
    }
}
