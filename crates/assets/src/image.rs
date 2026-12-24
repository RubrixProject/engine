//! Pictures while somebody still works on them, and their smaller versions.

use crate::colour::{decode, encode};
use crate::texture::full_levels;
use crate::{Error, Meaning, Packing, Texture, error};

/// Rows from top to bottom, four bytes for each pixel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    pixels: Vec<[u8; 4]>,
}

/// Which pixels of a row a new pixel covers: the first one, and how much of each.
struct Cover {
    first: usize,
    shares: Vec<f32>,
}

/// For each pixel of a new row what it covers in the old one.
fn covers(old: u32, new: u32) -> Vec<Cover> {
    let step = f64::from(old) / f64::from(new);
    let one = |n: u32| {
        let (begin, end) = (f64::from(n) * step, (f64::from(n + 1) * step).min(f64::from(old)));
        // Rounding must not add a pixel that is covered by a billionth.
        let (first, last) = ((begin + 1e-6) as u32, ((end - 1e-6) as u32).min(old - 1));
        let part = |p: u32| (end.min(f64::from(p + 1)) - begin.max(f64::from(p))) / (end - begin);
        Cover { first: first as usize, shares: (first..=last).map(|p| part(p) as f32).collect() }
    };
    (0..new).map(one).collect()
}

impl Image {
    pub fn new(width: u32, height: u32, pixels: Vec<[u8; 4]>) -> Result<Image, Error> {
        let sides = 1..=Texture::MAX_SIDE;
        if !sides.contains(&width) || !sides.contains(&height) {
            return error(format!("an image has {width}x{height} pixels, allowed is 1 to {}", Texture::MAX_SIDE));
        }
        if pixels.len() as u64 != u64::from(width) * u64::from(height) {
            return error(format!("an image with {width}x{height} pixels has {} of them", pixels.len()));
        }
        Ok(Image { width, height, pixels })
    }

    /// An image that is calculated, pixel by pixel.
    pub fn paint(width: u32, height: u32, mut pixel: impl FnMut(u32, u32) -> [u8; 4]) -> Result<Image, Error> {
        let sides = 1..=Texture::MAX_SIDE;
        if !sides.contains(&width) || !sides.contains(&height) {
            return Image::new(width, height, Vec::new());
        }
        Image::new(
            width,
            height,
            (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| pixel(x, y)).collect(),
        )
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn pixels(&self) -> &[[u8; 4]] {
        &self.pixels
    }

    /// The same image in another size, at least one pixel. Each new pixel is the average of what it covers: of light
    /// for colours, of directions for normals.
    pub fn resized(&self, width: u32, height: u32, meaning: Meaning) -> Image {
        let (width, height) = (width.clamp(1, Texture::MAX_SIDE), height.clamp(1, Texture::MAX_SIDE));
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let table: [f32; 256] = std::array::from_fn(|code| {
            let share = code as f32 / 255.0;
            match meaning {
                Meaning::Colour => decode(share),
                Meaning::Numbers => share,
                Meaning::Normals => share * 2.0 - 1.0,
            }
        });
        let read = |[r, g, b, a]: [u8; 4]| {
            let [r, g, b] = [r, g, b].map(|code| table[usize::from(code)]);
            // Two numbers describe a direction completely.
            let b = if meaning == Meaning::Normals { (1.0 - r * r - g * g).max(0.0).sqrt() } else { b };
            ([r, g, b], f32::from(a) / 255.0)
        };
        let code = |share: f32| (share.clamp(0.0, 1.0) * 255.0).round() as u8;
        let write = |colour: [f32; 3], opacity: f32| {
            let [r, g, b] = match meaning {
                Meaning::Colour => colour.map(|c| code(encode(c.clamp(0.0, 1.0)))),
                Meaning::Numbers => colour.map(code),
                Meaning::Normals => {
                    let length = colour.iter().map(|c| c * c).sum::<f32>().sqrt();
                    let sound = if length > 1e-6 { colour.map(|c| c / length) } else { [0.0, 0.0, 1.0] };
                    sound.map(|c| code(c * 0.5 + 0.5))
                }
            };
            [r, g, b, code(opacity)]
        };

        let (across, down) = (covers(self.width, width), covers(self.height, height));
        let mut pixels = Vec::with_capacity(width as usize * height as usize);
        for row in &down {
            for column in &across {
                // Colours count as much as they are opaque, or the invisible colour around a leaf would show at its edge.
                let (mut plain, mut opaque, mut opacity) = ([0.0f32; 3], [0.0f32; 3], 0.0f32);
                for (y, high) in row.shares.iter().enumerate() {
                    let begin = (row.first + y) * self.width as usize + column.first;
                    for (wide, pixel) in column.shares.iter().zip(&self.pixels[begin..]) {
                        let share = wide * high;
                        let (colour, alpha) = read(*pixel);
                        for n in 0..3 {
                            plain[n] += colour[n] * share;
                            opaque[n] += colour[n] * share * alpha;
                        }
                        opacity += share * alpha;
                    }
                }
                let weigh = meaning == Meaning::Colour && opacity > 1e-3;
                pixels.push(write(if weigh { opaque.map(|c| c / opacity) } else { plain }, opacity));
            }
        }
        Image { width, height, pixels }
    }

    /// Part of the pixels that stay when everything less opaque than `cut_off` is a hole, after opacity was
    /// multiplied.
    fn covered(&self, cut_off: f32, times: f32) -> f64 {
        let stays = self.pixels.iter().filter(|p| f32::from(p[3]) / 255.0 * times >= cut_off).count();
        stays as f64 / self.pixels.len() as f64
    }

    /// This image and its smaller versions, each half as large, down to one pixel.
    ///
    /// `cut_off` is that of the material. If it is not 0, each version keeps as much opaque as this one. Otherwise trees
    /// would lose their leaves in the distance.
    pub fn versions(self, meaning: Meaning, cut_off: f32) -> Vec<Image> {
        let wanted = self.covered(cut_off, 1.0);
        let mut plain = vec![self];
        while let Some(last) = plain.last()
            && last.width.max(last.height) > 1
        {
            plain.push(last.resized(last.width / 2, last.height / 2, meaning));
        }
        if cut_off > 0.0 {
            for version in &mut plain[1..] {
                let (mut low, mut high) = (0.0, 8.0);
                for _ in 0..16 {
                    let middle = (low + high) / 2.0;
                    if version.covered(cut_off, middle) < wanted { low = middle } else { high = middle }
                }
                for pixel in &mut version.pixels {
                    pixel[3] = (f32::from(pixel[3]) * high).round().min(255.0) as u8;
                }
            }
        }
        plain
    }

    /// A texture with four bytes for each pixel, and with all smaller versions. The crate `import` makes textures that
    /// need a quarter of the memory.
    pub fn into_texture(self, meaning: Meaning, cut_off: f32) -> Result<Texture, Error> {
        let (width, height) = (self.width, self.height);
        let bytes = self.versions(meaning, cut_off).iter().flat_map(|v| v.pixels.as_flattened()).copied().collect();
        Texture::new(meaning, Packing::Plain, width, height, full_levels(width, height), bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(meaning: Meaning, pixels: [[u8; 4]; 4]) -> [u8; 4] {
        Image::new(2, 2, pixels.to_vec()).unwrap().resized(1, 1, meaning).pixels[0]
    }

    #[test]
    fn averages_fit_the_meaning() {
        let (black, white) = ([0, 0, 0, 255], [255; 4]);
        // Half the light is 188 as a colour, not 128.
        assert_eq!(check(Meaning::Colour, [black, white, white, black]), [188, 188, 188, 255]);
        assert_eq!(check(Meaning::Numbers, [black, white, white, black]), [128, 128, 128, 255]);
        // What nobody sees does not colour the rest.
        let hidden = [255, 0, 0, 0];
        assert_eq!(check(Meaning::Colour, [hidden, [0, 0, 255, 255], hidden, hidden]), [0, 0, 255, 64]);
        // Two slopes against each other are flat, and a direction always has the length 1.
        let (left, right) = ([40, 128, 200, 255], [215, 128, 200, 255]);
        assert_eq!(check(Meaning::Normals, [left, right, right, left]), [128, 128, 255, 255]);
        let tilted = check(Meaning::Normals, [left, left, left, [128, 128, 255, 255]]);
        let length: f32 = tilted[..3].iter().map(|c| (f32::from(*c) / 127.5 - 1.0).powi(2)).sum();
        assert!((length - 1.0).abs() < 0.02, "{tilted:?}");
    }

    #[test]
    fn every_pixel_counts_as_much_as_it_covers() {
        // Five pixels become two: each takes two and a half of them.
        let row = Image::paint(5, 1, |x, _| [x as u8 * 10, 0, 0, 255]).unwrap();
        let two = row.resized(2, 1, Meaning::Numbers);
        assert_eq!(two.pixels.iter().map(|p| p[0]).collect::<Vec<_>>(), [8, 32]);
        // Larger ones repeat.
        let more = row.resized(10, 2, Meaning::Numbers);
        assert_eq!(more.pixels[13..17].iter().map(|p| p[0]).collect::<Vec<_>>(), [10, 20, 20, 30]);
        for (old, new) in [(7, 3), (3, 7), (8192, 1), (1, 1), (640, 639)] {
            for cover in covers(old, new) {
                assert!((cover.shares.iter().sum::<f32>() - 1.0).abs() < 1e-3);
                assert!(cover.first + cover.shares.len() <= old as usize);
            }
        }
    }

    #[test]
    fn textures_have_all_versions() {
        let texture =
            Image::paint(20, 6, |x, y| [x as u8, y as u8, 0, 255]).unwrap().into_texture(Meaning::Colour, 0.0).unwrap();
        assert_eq!(texture.levels(), 5);
        assert_eq!(
            (0..5).map(|l| texture.level_size(l)).collect::<Vec<_>>(),
            [(20, 6), (10, 3), (5, 1), (2, 1), (1, 1)]
        );
        assert!(Image::new(2, 2, vec![[0; 4]; 5]).is_err());
        assert!(Image::paint(9000, 1, |_, _| [0; 4]).is_err());
        assert!(Image::paint(0, 1, |_, _| [0; 4]).is_err());
    }

    #[test]
    fn leaves_stay_in_the_distance() {
        // Thin stripes, three quarters of them are holes.
        let stripes = Image::paint(64, 64, |x, _| [90, 160, 60, if x % 4 == 0 { 255 } else { 0 }]).unwrap();
        for (kept, cut_off) in [(true, 0.5), (false, 0.0)] {
            let versions = stripes.clone().versions(Meaning::Colour, cut_off);
            // From the third version on, every pixel would be a quarter opaque: nothing would be left.
            let share = versions[3].covered(0.5, 1.0);
            assert_eq!(share > 0.2, kept, "{share}");
        }
    }
}
