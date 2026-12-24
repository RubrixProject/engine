//! Rows with words become lines on top of the picture. See `contracts/docs/game-interface.md`, "Cameras and words".

use assets::Srgb;
use game_interface::{description::Role, usual};
use renderer::{Error, Overlay};
use runtime::Tables;
use words::{Line, Words};

use crate::{Values, number};

/// So many lines of a game are looked at.
const MAX_LINES: usize = 1024;
/// Lines may begin a little outside of the picture, but not at the end of the world.
const FURTHEST: f32 = 10.0;
/// Height of the largest line, in heights of the picture.
const LARGEST: f32 = 2.0;

/// What a line looks like, without its text.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Head {
    at: [f32; 2],
    size: f32,
    colour: u32,
    bytes: u32,
}

/// The lines of one game.
#[derive(Default)]
pub(crate) struct Lines {
    /// Opened for the first line. Many games have none.
    words: Option<Words>,
    /// All lines behind each other, a [`Head`] and then its text. Those of this tick, and those that are shown.
    new: Vec<u8>,
    shown: Vec<u8>,
    /// Which kinds of mistakes the author knows already.
    told: [bool; 3],
}

/// The text of a row, up to the first zero or the first byte that is not text. `false` if there is such a byte.
fn text(bytes: &[u8]) -> (&str, bool) {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    match std::str::from_utf8(&bytes[..end]) {
        Ok(text) => (text, true),
        Err(e) => (std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default(), false),
    }
}

impl Lines {
    /// Shows what `player` should read. Costs little if nothing has changed.
    pub fn update(
        &mut self,
        tables: &Tables<'_>,
        player: u32,
        overlay: &mut Overlay,
        notes: &mut Vec<String>,
    ) -> Result<(), Error> {
        self.new.clear();
        let (new, told, mut room) = (&mut self.new, &mut self.told, MAX_LINES);
        let mut tell = |kind: usize, note: String| {
            if !std::mem::replace(&mut told[kind], true) {
                notes.push(note);
            }
        };
        for table in tables.iter() {
            let values = |role| table.with_role(role).map(|c| c.values);
            let (Some(words), Some(place)) = (values(Role::Words), values(Role::Screen)) else { continue };
            let [size, colour, whose]: [Option<Values<'_>>; 3] = [Role::Size, Role::Colour, Role::Player].map(values);
            for row in 0..table.rows() {
                let theirs = whose.as_ref().is_none_or(|whose| [0, player].contains(&number(whose, row)));
                let (text, good) = text(words.get(row).unwrap_or_default());
                if !theirs || (text.is_empty() && good) {
                    continue;
                }
                let name = &table.info.name;
                if !good {
                    tell(
                        0,
                        format!("table {name}, row {row}: the words are no UTF-8, so only their beginning is shown"),
                    );
                }
                let at: [f32; 2] = number(&place, row);
                let size = size.as_ref().map_or(usual::SIZE, |size| number(size, row));
                if !at.iter().all(|v| v.abs() <= FURTHEST) || !(1e-3..=LARGEST).contains(&size) {
                    let note =
                        format!("table {name}, row {row}: a line at {at:?} with the height {size} cannot be shown");
                    tell(1, note);
                    continue;
                }
                if room == 0 {
                    tell(2, format!("there are too many words, and only the first {MAX_LINES} lines are shown"));
                    break;
                }
                room -= 1;
                let colour = colour.as_ref().map_or(0xFF_FF_FF, |colour| number::<u32>(colour, row) & 0xFF_FF_FF);
                new.extend_from_slice(bytemuck::bytes_of(&Head { at, size, colour, bytes: text.len() as u32 }));
                new.extend_from_slice(text.as_bytes());
            }
        }
        if self.new == self.shown {
            return Ok(());
        }
        std::mem::swap(&mut self.new, &mut self.shown);
        let words = match &mut self.words {
            Some(words) => words,
            None => self.words.insert(Words::new().map_err(Error::Refused)?),
        };
        let mut rest = self.shown.as_slice();
        let lines = std::iter::from_fn(|| {
            let (head, more) = rest.split_at_checked(size_of::<Head>())?;
            let Head { at, size, colour, bytes } = bytemuck::pod_read_unaligned(head);
            let (text, more) = more.split_at_checked(bytes as usize)?;
            rest = more;
            Some(Line { text: std::str::from_utf8(text).unwrap_or_default(), at, size, colour: Srgb::hex(colour) })
        });
        if words.show(lines, overlay) > 0 {
            tell(2, "there are too many words, and some letters are not shown".into());
        }
        Ok(())
    }
}
