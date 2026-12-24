//! A finished picture: read from the card, kept as a PNG file, compared with another one.

use std::io::Cursor;
use std::path::Path;

use gpu::{Gpu, Texture};

/// Differences up to this many steps of 255 come from rounding and from different drivers.
const STEP: u8 = 8;
/// The average over all pixels may differ by this much. Finds small mistakes that are everywhere.
const AVERAGE: f64 = 0.8;

/// Rows from top to bottom, four bytes for each pixel: red, green, blue, 255.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// How much two pictures differ.
#[derive(Clone, Debug)]
pub struct Comparison {
    /// The largest difference of one colour in one pixel.
    pub worst: u8,
    /// Part of the pixels that differ clearly.
    pub clearly: f64,
    /// Average difference over everything.
    pub average: f64,
    /// Black where both are the same, brighter where they are not.
    pub difference: Picture,
}

impl Comparison {
    /// Edges of triangles fall a little differently on every card, and textures are blurred a little differently. So this
    /// part of all pixels may differ more than by rounding.
    pub fn is_same(&self, may_differ: f64) -> bool {
        self.clearly <= may_differ && self.average <= AVERAGE
    }
}

impl Picture {
    /// Reads a picture back from the card. Waits for it.
    pub fn read(gpu: &Gpu, texture: &Texture) -> Result<Picture, gpu::Error> {
        let pixels = gpu.read_texture(texture)?;
        Ok(Picture { width: texture.width(), height: texture.height(), pixels })
    }

    /// The content of a PNG file.
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        encoder.set_compression(png::Compression::Balanced);
        let colours: Vec<u8> = self.pixels.as_chunks::<4>().0.iter().flat_map(|p| &p[..3]).copied().collect();
        encoder.write_header().and_then(|mut w| w.write_image_data(&colours)).map_err(|e| e.to_string())?;
        Ok(file)
    }

    /// Reads what [`Picture::to_png`] made: three colours with 8 bits.
    pub fn from_png(file: &[u8]) -> Result<Picture, String> {
        let mut reader = png::Decoder::new(Cursor::new(file)).read_info().map_err(|e| e.to_string())?;
        let mut colours = vec![0; reader.output_buffer_size().ok_or("too large")?];
        let info = reader.next_frame(&mut colours).map_err(|e| e.to_string())?;
        if (info.color_type, info.bit_depth) != (png::ColorType::Rgb, png::BitDepth::Eight) {
            return Err("not three colours with 8 bits".into());
        }
        let pixels = colours.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
        Ok(Picture { width: info.width, height: info.height, pixels })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let what = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| what(&e))?;
        }
        std::fs::write(path, self.to_png().map_err(|e| what(&e))?).map_err(|e| what(&e))
    }

    pub fn load(path: &Path) -> Result<Picture, String> {
        let what = |e: &dyn std::fmt::Display| format!("cannot read {}: {e}", path.display());
        Picture::from_png(&std::fs::read(path).map_err(|e| what(&e))?).map_err(|e| what(&e))
    }

    /// A smaller picture. Each of its pixels is the average of `by` times `by` pixels. What is left over at the right
    /// and lower edge is ignored.
    pub fn smaller(&self, by: u32) -> Picture {
        let (width, height) = (self.width / by, self.height / by);
        let (pixels, _) = self.pixels.as_chunks::<4>();
        let average = |x: u32, y: u32| {
            let mut sum = [0; 4];
            for row in y * by..(y + 1) * by {
                let start = (row * self.width + x * by) as usize;
                for pixel in &pixels[start..start + by as usize] {
                    (0..4).for_each(|n| sum[n] += u32::from(pixel[n]));
                }
            }
            sum.map(|s| ((s + by * by / 2) / (by * by)) as u8)
        };
        let pixels =
            (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).flat_map(|(x, y)| average(x, y)).collect();
        Picture { width, height, pixels }
    }

    pub fn compare(&self, other: &Picture) -> Result<Comparison, String> {
        if (self.width, self.height) != (other.width, other.height) {
            let sizes = [self, other].map(|p| format!("{}x{}", p.width, p.height));
            return Err(format!("one picture has {} pixels, the other {}", sizes[0], sizes[1]));
        }
        let (mut worst, mut clearly, mut sum) = (0u8, 0u64, 0u64);
        let mut difference = Vec::with_capacity(self.pixels.len());
        for (a, b) in self.pixels.as_chunks::<4>().0.iter().zip(other.pixels.as_chunks::<4>().0) {
            let steps = [0, 1, 2].map(|n| a[n].abs_diff(b[n]));
            let most = steps.into_iter().max().unwrap_or(0);
            worst = worst.max(most);
            clearly += u64::from(most > STEP);
            sum += steps.map(u64::from).iter().sum::<u64>();
            difference.extend(steps.map(|s| s.saturating_mul(8)));
            difference.push(255);
        }
        let count = f64::from(self.width) * f64::from(self.height);
        Ok(Comparison {
            worst,
            clearly: clearly as f64 / count,
            average: sum as f64 / (3.0 * count),
            difference: Picture { pixels: difference, ..*self },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> Picture {
        let pixels = (0..64 * 32u32).flat_map(|n| [(n % 64) as u8 * 4, (n / 64) as u8 * 8, 77, 255]).collect();
        Picture { width: 64, height: 32, pixels }
    }

    #[test]
    fn files_keep_every_pixel() {
        let folder = std::env::temp_dir().join(format!("pictures-{}", std::process::id()));
        let path = folder.join("deep/ramp.png");
        ramp().save(&path).unwrap();
        assert_eq!(Picture::load(&path).unwrap(), ramp());
        std::fs::write(&path, "not a picture").unwrap();
        assert!(Picture::load(&path).unwrap_err().contains("ramp.png"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_smaller_picture_has_the_average_of_each_square() {
        let small = ramp().smaller(4);
        assert_eq!((small.width, small.height), (16, 8));
        // Four columns with the colours 0, 4, 8, 12, then 16 and so on. Four rows with 0, 8, 16, 24.
        assert_eq!(small.pixels[..8], [6, 12, 77, 255, 22, 12, 77, 255]);
        assert_eq!(small.pixels[16 * 4..16 * 4 + 4], [6, 44, 77, 255]);
        // Three columns and two rows are left over.
        assert_eq!((ramp().smaller(5).width, ramp().smaller(5).height), (12, 6));
        assert_eq!(ramp().smaller(1), ramp());
        // 2.5 becomes 3, and 2.25 becomes 2.
        let four = [[2, 2, 9, 255], [3, 2, 9, 255], [2, 2, 9, 255], [3, 3, 9, 255]].concat();
        assert_eq!(Picture { width: 2, height: 2, pixels: four }.smaller(2).pixels, [3, 2, 9, 255]);
    }

    #[test]
    fn small_differences_are_allowed_and_real_ones_are_not() {
        let changed = |change: &dyn Fn(usize, &mut u8)| {
            let mut other = ramp();
            other.pixels.iter_mut().enumerate().filter(|(n, _)| n % 4 != 3).for_each(|(n, v)| change(n, v));
            ramp().compare(&other).unwrap()
        };
        assert!(changed(&|_, _| {}).is_same(0.004));
        assert!(
            changed(&|n, v| if n % 400 == 0 {
                *v = v.saturating_add(8)
            })
            .is_same(0.004)
        );
        // One pixel of an edge, then a whole row, then everything a little.
        assert!(
            changed(&|n, v| if n == 0 {
                *v = 255
            })
            .is_same(0.004)
        );
        assert!(
            !changed(&|n, v| if n < 256 {
                *v = 255
            })
            .is_same(0.004)
        );
        assert!(!changed(&|_, v| *v = v.saturating_add(2)).is_same(0.004));
        let small = Picture { height: 16, pixels: vec![0; 64 * 16 * 4], width: 64 };
        assert!(ramp().compare(&small).unwrap_err().contains("64x16"));
    }
}
