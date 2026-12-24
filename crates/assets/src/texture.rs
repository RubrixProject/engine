use crate::{Error, error};

/// What the numbers of a texture mean. Decides how the card reads them, so that no shader has to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Meaning {
    /// Colours as in an image file (sRGB), and opacity.
    Colour,
    /// Plain numbers from 0 to 1.
    Numbers,
    /// Directions: x and y from -1 to 1, stored as 0 to 1. z follows from them.
    Normals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Packing {
    /// Four bytes for each pixel.
    Plain,
    /// Squares of 4x4 pixels in 16 bytes: BC7, and BC5 for normals. A quarter of the memory.
    Blocks,
}

impl Packing {
    pub fn block_side(self) -> u32 {
        if self == Packing::Blocks { 4 } else { 1 }
    }

    /// Bytes of a picture of this size.
    pub fn bytes(self, width: u32, height: u32) -> u64 {
        let side = self.block_side();
        let block = if self == Packing::Blocks { 16 } else { 4 };
        u64::from(width.div_ceil(side)) * u64::from(height.div_ceil(side)) * block
    }
}

/// A picture and its smaller versions, each half as large, down to one pixel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture {
    meaning: Meaning,
    packing: Packing,
    width: u32,
    height: u32,
    levels: u32,
    bytes: Vec<u8>,
}

impl Texture {
    /// The largest side.
    pub const MAX_SIDE: u32 = 8192;

    /// `bytes` holds all versions behind each other, the largest first.
    pub fn new(
        meaning: Meaning,
        packing: Packing,
        width: u32,
        height: u32,
        levels: u32,
        bytes: Vec<u8>,
    ) -> Result<Texture, Error> {
        let side = packing.block_side();
        if width == 0 || height == 0 || width > Texture::MAX_SIDE || height > Texture::MAX_SIDE {
            return error(format!("a texture has {width}x{height} pixels, allowed is 1 to {}", Texture::MAX_SIDE));
        }
        if !width.is_multiple_of(side) || !height.is_multiple_of(side) {
            return error(format!(
                "a texture in blocks has {width}x{height} pixels, but both sides must be multiples of {side}"
            ));
        }
        if levels == 0 || levels > full_levels(width, height) {
            return error(format!("a texture with {width}x{height} pixels has {levels} versions"));
        }
        let texture = Texture { meaning, packing, width, height, levels, bytes };
        let wanted: u64 = (0..levels).map(|l| texture.level_bytes(l)).sum();
        if texture.bytes.len() as u64 != wanted {
            return error(format!("a texture has {} bytes and needs {wanted}", texture.bytes.len()));
        }
        Ok(texture)
    }

    /// One colour everywhere.
    pub fn uniform(meaning: Meaning, pixel: [u8; 4]) -> Texture {
        Texture { meaning, packing: Packing::Plain, width: 1, height: 1, levels: 1, bytes: pixel.to_vec() }
    }

    pub fn meaning(&self) -> Meaning {
        self.meaning
    }
    pub fn packing(&self) -> Packing {
        self.packing
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn levels(&self) -> u32 {
        self.levels
    }
    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    pub fn level_size(&self, level: u32) -> (u32, u32) {
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    fn level_bytes(&self, level: u32) -> u64 {
        let (width, height) = self.level_size(level);
        self.packing.bytes(width, height)
    }

    /// One of the versions. Empty if it does not exist.
    pub fn level(&self, level: u32) -> &[u8] {
        let start: u64 = (0..level).map(|l| self.level_bytes(l)).sum();
        let end = start + self.level_bytes(level);
        self.bytes.get(start as usize..end as usize).unwrap_or_default()
    }
}

/// How many versions there are until only one pixel is left.
pub(crate) fn full_levels(width: u32, height: u32) -> u32 {
    32 - width.max(height).leading_zeros()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_checked() {
        let blocks = |w, h, levels, bytes| Texture::new(Meaning::Colour, Packing::Blocks, w, h, levels, vec![0; bytes]);
        let good = blocks(8, 4, 4, 32 + 16 + 16 + 16).unwrap();
        assert_eq!([0, 1, 2, 3, 4].map(|l| good.level(l).len()), [32, 16, 16, 16, 0]);
        assert!(blocks(8, 4, 4, 79).is_err(), "too short");
        assert!(blocks(8, 4, 5, 96).is_err(), "more versions than there can be");
        assert!(blocks(6, 4, 1, 32).is_err(), "not whole blocks");
        assert!(blocks(0, 4, 1, 0).is_err());
        assert!(blocks(16384, 4, 1, 65536).is_err());
        assert!(Texture::new(Meaning::Numbers, Packing::Plain, 3, 5, 3, vec![0; 60 + 8 + 4]).is_ok());
    }
}
