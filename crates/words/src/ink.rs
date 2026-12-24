//! Draws one letter as a map of distances to its edge.

use ab_glyph::{Outline, OutlineCurve, Point};

/// Pixels of the texture for one em. Letters on a screen are about as large, or a little larger.
pub const EM: u32 = 40;
/// Distances are known up to so many pixels on both sides of the edge.
pub const RANGE: u32 = 4;
/// Each pixel is looked at in so many rows and columns.
const FINE: u32 = 4;
/// A curve becomes so many straight pieces.
const PIECES: u16 = 8;

pub struct Letter {
    pub width: u32,
    pub height: u32,
    /// 0 is far outside, 128 on the edge, 255 far inside.
    pub distances: Vec<u8>,
    /// Left, top, right and bottom around the baseline at the beginning of the letter, in ems, y down.
    pub corners: [f32; 4],
}

impl Letter {
    /// All letters have the same height: from the highest accent (`above`) to the lowest tail (`below`), in ems.
    pub fn draw(outline: &Outline, units: f32, above: f32, below: f32) -> Letter {
        let em = EM as f32;
        let (min, max) =
            (outline.bounds.min.x.min(outline.bounds.max.x), outline.bounds.max.x.max(outline.bounds.min.x));
        let left = (min / units * em).floor() - RANGE as f32;
        let right = (max / units * em).ceil() + RANGE as f32;
        let top = -(above * em).ceil() - RANGE as f32;
        let bottom = (below * em).ceil() + RANGE as f32;
        let (width, height) = ((right - left) as u32, (bottom - top) as u32);

        let fine = |p: &Point| {
            let scale = em * FINE as f32;
            [p.x / units * scale - left * FINE as f32, -p.y / units * scale - top * FINE as f32]
        };
        let (columns, rows) = ((width * FINE) as usize, (height * FINE) as usize);
        let inside = fill(&lines(outline, fine), columns, rows);
        // How far the nearest place inside and the nearest one outside is, up or down in each column.
        let [to_inside, to_outside] = [true, false].map(|wanted| nearest_in_column(&inside, columns, rows, wanted));

        let range = (RANGE * FINE) as usize;
        let mut distances = Vec::with_capacity((width * height) as usize);
        for y in 0..height as usize {
            for x in 0..width as usize {
                // The middle of a pixel lies between two fine ones. Half of a fine one does not matter.
                let (cx, cy) = (x * FINE as usize + FINE as usize / 2, y * FINE as usize + FINE as usize / 2);
                let is_inside = inside[cy * columns + cx];
                let others = &(if is_inside { &to_outside } else { &to_inside })[cy * columns..][..columns];
                let first = cx.saturating_sub(range);
                let nearest = others[first..(cx + range + 1).min(columns)].iter().enumerate().map(|(n, up)| {
                    let across = (first + n).abs_diff(cx) as f32;
                    across * across + f32::from(*up) * f32::from(*up)
                });
                let distance = (nearest.fold(f32::MAX, f32::min).sqrt() - 0.5) / range as f32;
                let signed = if is_inside { distance } else { -distance };
                distances.push((signed.clamp(-1.0, 1.0) * 127.5 + 127.5).round() as u8);
            }
        }
        Letter { width, height, distances, corners: [left, top, right, bottom].map(|v| v / em) }
    }
}

/// The outline as straight lines.
fn lines(outline: &Outline, place: impl Fn(&Point) -> [f32; 2]) -> Vec<[[f32; 2]; 2]> {
    let mut all = Vec::new();
    for curve in &outline.curves {
        let points = match curve {
            OutlineCurve::Line(a, b) => vec![place(a), place(b)],
            OutlineCurve::Quad(a, b, c) => bend(&[place(a), place(b), place(c)]),
            OutlineCurve::Cubic(a, b, c, d) => bend(&[place(a), place(b), place(c), place(d)]),
        };
        all.extend(points.windows(2).map(|two| [two[0], two[1]]));
    }
    all
}

/// Points on a curve, by De Casteljau.
fn bend(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let at = |step: u16| {
        let t = f32::from(step) / f32::from(PIECES);
        let mut left = points.to_vec();
        while left.len() > 1 {
            left = left.windows(2).map(|p| [0, 1].map(|n| p[0][n] + (p[1][n] - p[0][n]) * t)).collect();
        }
        left[0]
    };
    (0..=PIECES).map(at).collect()
}

/// Which places are inside. Parts of a letter may lie over each other, so it counts how often the outline goes around.
fn fill(lines: &[[[f32; 2]; 2]], columns: usize, rows: usize) -> Vec<bool> {
    let mut inside = vec![false; columns * rows];
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for (row, places) in inside.chunks_exact_mut(columns).enumerate() {
        let y = row as f32 + 0.5;
        crossings.clear();
        crossings.extend(lines.iter().filter(|[a, b]| (a[1] <= y) != (b[1] <= y)).map(|[a, b]| {
            let x = a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]);
            (x, if a[1] < b[1] { 1 } else { -1 })
        }));
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut around = 0;
        let mut crossed = crossings.iter().peekable();
        for (column, place) in places.iter_mut().enumerate() {
            while let Some((_, way)) = crossed.next_if(|(x, _)| *x <= column as f32 + 0.5) {
                around += way;
            }
            *place = around != 0;
        }
    }
    inside
}

/// For each place, how far up or down the nearest one is that is inside, or outside.
fn nearest_in_column(inside: &[bool], columns: usize, rows: usize, wanted: bool) -> Vec<u16> {
    // Further than anybody asks.
    const FAR: u16 = 10_000;
    let mut far = vec![FAR; columns * rows];
    for column in 0..columns {
        let mut last = FAR;
        for row in 0..rows {
            let n = row * columns + column;
            last = if inside[n] == wanted { 0 } else { (last + 1).min(FAR) };
            far[n] = last;
        }
        for row in (0..rows).rev() {
            let n = row * columns + column;
            last = if inside[n] == wanted { 0 } else { (last + 1).min(FAR) };
            far[n] = far[n].min(last);
        }
    }
    far
}

#[cfg(test)]
mod tests {
    use super::*;
    use ab_glyph::{Rect, point};

    /// Two squares that lie half over each other are one shape without a seam.
    #[test]
    fn distances_are_those_to_the_edge() {
        let square = |x: f32| {
            let corners = [point(x, 0.0), point(x + 0.5, 0.0), point(x + 0.5, 0.5), point(x, 0.5)];
            (0..4).map(move |n| OutlineCurve::Line(corners[n], corners[(n + 1) % 4]))
        };
        let bounds = Rect { min: point(0.0, 0.0), max: point(0.75, 0.5) };
        let outline = Outline { bounds, curves: square(0.0).chain(square(0.25)).collect() };
        let letter = Letter::draw(&outline, 1.0, 1.0, 0.25);
        assert_eq!((letter.width, letter.height), (30 + 2 * RANGE, 50 + 2 * RANGE));
        assert_eq!(letter.corners, [-0.1, -1.1, 0.85, 0.35]);
        // Up from the baseline at 40 pixels, and one row of pixels further in each time.
        let at = |x: u32, y: u32| letter.distances[((y + RANGE) * letter.width + x + RANGE) as usize];
        let row: Vec<u8> = (0..30).map(|x| at(x, 30)).collect();
        assert!(row[4..26].iter().all(|d| *d == 255), "a seam: {row:?}");
        let wanted = |pixels: f32| (127.5 + 127.5 * pixels / RANGE as f32) as i32;
        for (x, pixels) in [(0u32, 0.5), (1, 1.5), (2, 2.5)] {
            assert!((i32::from(at(x, 30)) - wanted(pixels)).abs() < 12, "{x}: {} {}", at(x, 30), wanted(pixels));
        }
        assert!(at(10, 41) < 128 && at(10, 39) > 128 && at(10, 5) == 0);
    }
}
