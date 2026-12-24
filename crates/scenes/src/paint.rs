//! Textures that are calculated, so that no scene needs a file.

use assets::{Error, Image, Srgb};
use glam::Vec3;
use scenery::random::{chance, hills};

/// A height for every place of a picture that repeats. `x` and `y` go from 0 to 1, a height of 1 is as high as the
/// picture is wide.
pub fn bumps(side: u32, height: impl Fn(f32, f32) -> f32) -> Result<Image, Error> {
    let at = |x: u32, y: u32| height((x % side) as f32 / side as f32, (y % side) as f32 / side as f32) * side as f32;
    Image::paint(side, side, |x, y| {
        let slope = |a: (u32, u32), b: (u32, u32)| (at(b.0, b.1) - at(a.0, a.1)) / 2.0;
        let right = slope((x + side - 1, y), (x + 1, y));
        let down = slope((x, y + side - 1), (x, y + 1));
        // Green points up, as in glTF.
        let normal = Vec3::new(-right, down, 1.0).normalize();
        let [r, g, b] = (normal * 127.5 + 127.5).round().to_array().map(|c| c as u8);
        [r, g, b, 255]
    })
}

/// Squares in two colours. Everybody sees at once if they are blurred, turned or trembling.
pub fn chequers(side: u32, squares: u32, a: Srgb, b: Srgb) -> Result<Image, Error> {
    let size = (side / squares).max(1);
    Image::paint(side, side, |x, y| {
        let Srgb([r, g, b]) = if (x / size + y / size).is_multiple_of(2) { a } else { b };
        [r, g, b, 255]
    })
}

/// The letter F, which looks wrong when it is turned or mirrored. Red grows to the right and green downwards.
pub fn letter(side: u32) -> Result<Image, Error> {
    Image::paint(side, side, |x, y| {
        let (u, v) = (x * 16 / side, y * 16 / side);
        let ink = (4..=5).contains(&u) && (3..13).contains(&v)
            || (4..12).contains(&u) && (3..5).contains(&v)
            || (4..10).contains(&u) && (7..9).contains(&v);
        if ink { [250, 250, 245, 255] } else { [(30 + x * 200 / side) as u8, (30 + y * 180 / side) as u8, 60, 255] }
    })
}

/// Leaves on a branch, with nothing between them.
pub fn leaves(side: u32) -> Result<Image, Error> {
    // Middle, direction and length of each leaf, on a square with the side 1.
    let leaves: Vec<([f32; 2], f32, f32)> = (0..9)
        .map(|n| {
            let up = n as f32 / 8.0;
            let turn = if n % 2 == 0 { 0.75 } else { -0.75 };
            ([0.5 + turn * 0.24 * (1.1 - up), 0.85 - up * 0.68], turn, 0.33 - up * 0.1)
        })
        .collect();
    Image::paint(side, side, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / side as f32, (y as f32 + 0.5) / side as f32);
        let mut pixel = [70, 105, 35, 0];
        for (n, ([x, y], turn, length)) in leaves.iter().enumerate() {
            // Along the leaf and across it.
            let (sin, cos) = (turn * 1.2).sin_cos();
            let (dx, dy) = (u - x, v - y);
            let (along, across) = ((dx * sin - dy * cos) / length * 2.0, (dx * cos + dy * sin) / length * 2.0);
            let half = 0.42 * (1.0 - along * along) * (1.0 - 0.3 * along);
            if along.abs() < 1.0 && across.abs() < half {
                let vein = if across.abs() < 0.035 { 40 } else { 0 };
                pixel = [70 + n as u8 * 5 + vein, 125 + n as u8 * 4 + vein, 38 + vein, 255];
            }
        }
        if (u - 0.5).abs() < 0.012 && v > 0.15 {
            pixel = [96, 74, 48, 255];
        }
        pixel
    })
}

/// Hills with smaller hills on them, four times.
pub fn rough(x: f32, y: f32, [across, down]: [u32; 2], seed: u32) -> f32 {
    (0..4).map(|n| hills(x, y, [across << n, down << n], seed + n) * 0.5f32.powi(n as i32 + 1)).sum::<f32>() / 0.9375
}

/// Which stone of a wall lies at a place, and how far it is from the edge of that stone, in parts of its height. Every
/// second row is shifted by half a stone. `stretch` is how much wider than high they are.
pub fn bricks(x: f32, y: f32, across: u32, down: u32, stretch: f32) -> ([u32; 2], f32) {
    let v = y.rem_euclid(1.0) * down as f32;
    let row = v as u32;
    let u = x.rem_euclid(1.0) * across as f32 + (row % 2) as f32 * 0.5;
    let (u_part, v_part) = (u.fract(), v.fract());
    ([u as u32 % across, row], (u_part.min(1.0 - u_part) * stretch).min(v_part.min(1.0 - v_part)))
}

/// Which of many irregular stones lies at a place, and how far it is from the next one. `cells` in each direction.
pub fn pebbles(x: f32, y: f32, cells: u32, seed: u32) -> ([u32; 2], f32) {
    let (x, y) = (x.rem_euclid(1.0) * cells as f32, y.rem_euclid(1.0) * cells as f32);
    let (mut best, mut second, mut which) = (f32::MAX, f32::MAX, [0; 2]);
    for (dx, dy) in (0..9).map(|n| (n % 3, n / 3)) {
        let cell = [x as u32 + cells + dx - 1, y as u32 + cells + dy - 1].map(|c| c % cells);
        // Every cell has one stone, not quite in its middle.
        let off = |seed: u32| 0.8 * (chance(cell[0], cell[1], seed) - 0.5) - 0.5;
        let far = (x.fract() - dx as f32 - off(seed)).hypot(y.fract() - dy as f32 - off(seed + 1));
        if far < best {
            (second, best, which) = (best, far, cell);
        } else if far < second {
            second = far;
        }
    }
    (which, second - best)
}

/// What there is to see at one place of a surface.
pub struct Spot {
    /// As in a colour picker, from 0 to 1.
    pub colour: Vec3,
    /// In parts of the width of the picture.
    pub height: f32,
    pub roughness: f32,
    /// How much of the sky a place sees that lies deeper than others.
    pub open: f32,
}

/// The images of one surface: colour, normals, and a third one with corners, roughness and metal.
pub fn surface(side: u32, spot: impl Fn(f32, f32) -> Spot) -> Result<[Image; 3], Error> {
    let at = |n: u32| (n as f32 + 0.5) / side as f32;
    let spots: Vec<Spot> = (0..side * side).map(|n| spot(at(n % side), at(n / side))).collect();
    let here = |x: u32, y: u32| &spots[(y * side + x) as usize];
    let code = |share: f32| (share.clamp(0.0, 1.0) * 255.0).round() as u8;
    let colour = Image::paint(side, side, |x, y| {
        let [r, g, b] = here(x, y).colour.to_array().map(code);
        [r, g, b, 255]
    })?;
    let height = |x: f32, y: f32| here((x * side as f32) as u32 % side, (y * side as f32) as u32 % side).height;
    let normals = bumps(side, height)?;
    let numbers = Image::paint(side, side, |x, y| {
        let Spot { roughness, open, .. } = here(x, y);
        [code(*open), code(*roughness), 0, 255]
    })?;
    Ok([colour, normals, numbers])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything repeats without a visible edge, and uses its whole range.
    #[test]
    fn patterns_repeat_without_a_seam() {
        type Pattern = (&'static str, fn(f32, f32) -> f32);
        let patterns: [Pattern; 4] = [
            ("hills", |x, y| hills(x, y, [5, 3], 1)),
            ("rough", |x, y| rough(x, y, [4, 7], 2)),
            ("bricks", |x, y| bricks(x, y, 4, 8, 2.0).1),
            ("pebbles", |x, y| pebbles(x, y, 6, 3).1),
        ];
        for (name, pattern) in patterns {
            let (mut low, mut high) = (f32::MAX, f32::MIN);
            for n in 0..500 {
                let along = n as f32 / 500.0;
                for (a, b) in [((0.0, along), (1.0, along)), ((along, 0.0), (along, 1.0))] {
                    let step = (pattern(a.0 + 1e-4, a.1 + 1e-4) - pattern(b.0 - 1e-4, b.1 - 1e-4)).abs();
                    assert!(step < 0.02, "{name} jumps by {step} at {along}");
                }
                let here = pattern(along, (along * 7.3).fract());
                (low, high) = (low.min(here), high.max(here));
            }
            assert!((0.0..0.25).contains(&low) && (0.4..1.6).contains(&high), "{name}: {low} to {high}");
        }
    }
}
