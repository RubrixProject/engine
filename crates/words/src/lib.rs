//! Lines of text on top of a picture.
//!
//! There is one font, Open Sans (its licence is `LICENSE-OpenSans.txt`), and no layout: a line has a place and a height, and
//! its letters stand behind each other from left to right. That is enough for Latin, Greek and Cyrillic letters, and not
//! for scripts that go from right to left or whose letters join.
//!
//! Each letter is drawn once as a map of distances to its edge, into a texture that all sizes share. So a letter of any
//! size has smooth edges, and a dark rim around it costs nothing. This crate is the only one that knows `ab_glyph`.

mod ink;

use ab_glyph::{Font, FontRef, GlyphId, VariableFont};
use assets::Srgb;
use renderer::{Mark, Overlay};

use ink::{EM, Letter, RANGE};

const FONT: &[u8] = include_bytes!("../font/OpenSans.ttf");
/// Between regular and bold, so that thin parts do not get lost in front of a landscape.
const WEIGHT: f32 = 650.0;

/// All letters together cover a picture at most so many times. The rest is left out.
const LAYERS: f32 = 16.0;

/// A line of text for [`Words::show`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line<'a> {
    pub text: &'a str,
    /// Where on the picture: 0, 0 is the upper left corner and 1, 1 the lower right one. The same part of the line lies
    /// there.
    pub at: [f32; 2],
    /// Height in parts of the height of the picture.
    pub size: f32,
    pub colour: Srgb,
}

/// A letter that somebody has needed.
#[derive(Clone, Copy)]
enum Drawn {
    /// Corners around the baseline at the beginning of the letter, in ems, and in the texture.
    Here([f32; 4], [f32; 4]),
    /// A space.
    Nothing,
    /// The texture was full.
    NoRoom,
}

/// The font, and all letters that were needed so far.
pub struct Words {
    font: FontRef<'static>,
    /// For each letter of the font.
    letters: Vec<Option<Drawn>>,
    /// Where the next letter goes in the texture.
    next: [u32; 2],
    /// Above and below the baseline, in ems.
    above: f32,
    below: f32,
    marks: Vec<Mark>,
}

impl Words {
    pub fn new() -> Result<Words, String> {
        let mut font = FontRef::try_from_slice(FONT).map_err(|e| e.to_string())?;
        font.set_variation(b"wght", WEIGHT);
        let em = font.units_per_em().ok_or("the font has no size")?;
        let (above, below) = (font.ascent_unscaled() / em, -font.descent_unscaled() / em);
        let letters = vec![None; font.glyph_count()];
        Ok(Words { font, letters, next: [0; 2], above, below, marks: Vec::new() })
    }

    /// Replaces everything that lies on the picture by these lines. Returns how many letters had no room.
    pub fn show<'a>(&mut self, lines: impl IntoIterator<Item = Line<'a>>, overlay: &mut Overlay) -> usize {
        self.marks.clear();
        let (mut left_out, mut room) = (0, LAYERS);
        for line in lines {
            let first = self.marks.len();
            // Ems in parts of the height of the picture.
            let em = line.size / (self.above + self.below);
            let Srgb([r, g, b]) = line.colour;
            let colour = u32::from_le_bytes([r, g, b, 255]);
            let mut pen = 0.0;
            for letter in line.text.chars() {
                // Tabulators and ends of lines have no picture.
                let id = match self.font.glyph_id(if letter.is_control() { ' ' } else { letter }) {
                    // The font does not have this letter. A gap would hide that something is missing.
                    GlyphId(0) => self.font.glyph_id('?'),
                    id => id,
                };
                let drawn = self.letter(id, overlay);
                if let Drawn::NoRoom = drawn {
                    left_out += 1;
                    continue;
                }
                if let Drawn::Here([left, top, right, bottom], [u, v, u_end, v_end]) = drawn {
                    let covered = (right - left) * (bottom - top) * em * em;
                    if self.marks.len() >= Overlay::MOST || covered > room {
                        left_out += 1;
                        continue;
                    }
                    room -= covered;
                    self.marks.push(Mark {
                        anchor: line.at,
                        low: [pen + left * em, (self.above + top) * em],
                        high: [pen + right * em, (self.above + bottom) * em],
                        ink_low: [u, v],
                        ink_high: [u_end, v_end],
                        colour,
                        soft: 2.0 * RANGE as f32 / EM as f32 * em,
                    });
                }
                pen += self.advance(id) * em;
            }
            for mark in &mut self.marks[first..] {
                let [x, y] = [line.at[0] * pen, line.at[1] * line.size];
                (mark.low, mark.high) = ([mark.low[0] - x, mark.low[1] - y], [mark.high[0] - x, mark.high[1] - y]);
            }
        }
        overlay.set(&self.marks);
        left_out
    }

    /// How far the next letter is away, in ems.
    fn advance(&self, id: GlyphId) -> f32 {
        self.font.h_advance_unscaled(id) / self.font.units_per_em().unwrap_or(1.0)
    }

    /// Draws a letter if nobody has needed it before.
    fn letter(&mut self, id: GlyphId, overlay: &mut Overlay) -> Drawn {
        let place = usize::from(id.0);
        if let Some(known) = self.letters.get(place).copied().flatten() {
            return known;
        }
        let drawn = self.draw(id, overlay);
        if let Some(letter) = self.letters.get_mut(place) {
            *letter = Some(drawn);
        }
        drawn
    }

    fn draw(&mut self, id: GlyphId, overlay: &mut Overlay) -> Drawn {
        let em = self.font.units_per_em().unwrap_or(1.0);
        match self.font.outline(id) {
            None => Drawn::Nothing,
            Some(outline) => {
                let letter = Letter::draw(&outline, em, self.above, self.below);
                let side = Overlay::INK;
                let [mut x, mut y] = self.next;
                if x + letter.width > side {
                    (x, y) = (0, y + letter.height);
                }
                if letter.width > side || y + letter.height > side {
                    return Drawn::NoRoom;
                }
                overlay.draw_ink([x, y], letter.width, &letter.distances);
                self.next = [x + letter.width, y];
                let part = |pixels: u32| pixels as f32 / side as f32;
                let picture = [part(x), part(y), part(x + letter.width), part(y + letter.height)];
                Drawn::Here(letter.corners, picture)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Line<'_> {
        Line { text, at: [0.0, 0.0], size: 0.1, colour: Srgb::WHITE }
    }

    /// From the left edge of the first letter to the right one of the last.
    fn span(marks: &[Mark]) -> (f32, f32) {
        (marks[0].low[0], marks[marks.len() - 1].high[0])
    }

    #[test]
    fn a_line_lies_where_it_should() {
        let (mut words, mut overlay) = (Words::new().unwrap(), Overlay::default());
        assert_eq!(words.show([line("Coins 7")], &mut overlay), 0);
        // The space has no picture.
        assert_eq!(overlay.marks().len(), 6);
        let (left, right) = span(overlay.marks());
        assert!(left.abs() < 0.015 && (0.25..0.45).contains(&right), "{left} {right}");
        for mark in overlay.marks() {
            assert!(mark.low[1] > -0.02 && mark.high[1] < 0.12, "{mark:?}");
            assert!(mark.low[0] < mark.high[0] && mark.low[1] < mark.high[1]);
        }
        // In the middle, and at the lower right corner.
        words.show([Line { at: [0.5, 0.5], ..line("Coins 7") }], &mut overlay);
        let (left, right) = span(overlay.marks());
        assert!((left + right).abs() < 0.01, "{left} {right}");
        words.show([Line { at: [1.0, 1.0], ..line("Coins 7") }], &mut overlay);
        assert!(span(overlay.marks()).1.abs() < 0.015);
        // Digits have the same width, so that a clock does not tremble.
        words.show([line("1118")], &mut overlay);
        let ones = overlay.marks()[3].low[0];
        words.show([line("0008")], &mut overlay);
        assert!((ones - overlay.marks()[3].low[0]).abs() < 1e-6);
    }

    #[test]
    fn letters_are_drawn_once() {
        let (mut words, mut overlay) = (Words::new().unwrap(), Overlay::default());
        words.show([line("aaa")], &mut overlay);
        let first = overlay.marks()[0];
        assert_eq!((overlay.marks().len(), overlay.marks()[2].ink_low), (3, first.ink_low));
        words.show([line("Grün, Ελλάδα, Привет, 你好")], &mut overlay);
        // Letters that the font does not have are all the same question mark.
        let marks = overlay.marks();
        assert_eq!(marks[marks.len() - 1].ink_low, marks[marks.len() - 2].ink_low);
        words.show([line("a")], &mut overlay);
        assert_eq!(overlay.marks()[0].ink_low, first.ink_low);
    }

    /// Every letter there is, in far too many and far too large lines.
    #[test]
    fn floods_have_an_end() {
        let (mut words, mut overlay) = (Words::new().unwrap(), Overlay::default());
        let every: String = (0..0x3000).filter_map(char::from_u32).collect();
        let left_out = words.show([line(&every)], &mut overlay);
        assert!(left_out > 1000 && overlay.marks().len() < every.chars().count(), "{left_out}");
        let many = vec![Line { size: 0.02, ..line("many letters") }; 100_000];
        words.show(many, &mut overlay);
        assert_eq!(overlay.marks().len(), Overlay::MOST);
        let large = vec![Line { size: 1.0, ..line("WWWWWWWW") }; 100];
        assert!(words.show(large, &mut overlay) > 700);
    }
}
