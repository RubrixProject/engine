//! What is drawn, and how it must look.

use scenes::{Picture, Pixels};

pub struct Size {
    pub scene: &'static str,
    pub objects: usize,
    pub pixels: Pixels,
    /// The picture at the beginning of the way, made smaller. A card that draws something else is not fast, but wrong.
    ///
    /// After a change of the scenes, this command writes it again. Look at it before you commit:
    /// `graphics-check one --backend warp --size <n> --seconds 0 --picture <file>`
    right: &'static [u8],
}

/// The first one is tiny. A driver sees our shaders for the first time then and compiles them, which would disturb the
/// others. It also shows quickly if anything works at all.
pub const SIZES: [Size; 4] = [
    Size { scene: "town", objects: 500, pixels: (320, 180), right: include_bytes!("../pictures/0.png") },
    Size { scene: "valley", objects: 10_000, pixels: (1600, 900), right: include_bytes!("../pictures/1.png") },
    Size { scene: "valley", objects: 100_000, pixels: (1920, 1080), right: include_bytes!("../pictures/2.png") },
    Size { scene: "valley", objects: 1_000_000, pixels: (1920, 1080), right: include_bytes!("../pictures/3.png") },
];

/// The stored pictures are so much smaller in both directions. Every one of their pixels is the average of many, so
/// differences between cards at edges disappear.
const SMALLER: u32 = 10;
/// This part of the small pixels may differ clearly.
const MAY_DIFFER: f64 = 0.01;

/// How well a card did its work.
pub struct Checked {
    pub small: Picture,
    pub right: bool,
    /// Part of the small pixels that differ clearly.
    pub differs: f64,
    /// Average difference in steps of 255.
    pub average: f64,
}

impl Size {
    pub fn check(&self, picture: &Picture) -> Result<Checked, String> {
        let small = picture.smaller(SMALLER);
        let result = small.compare(&Picture::from_png(self.right)?)?;
        let right = result.is_same(MAY_DIFFER);
        Ok(Checked { small, right, differs: result.clearly, average: result.average })
    }
}
