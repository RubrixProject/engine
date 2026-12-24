//! Rows with words, as a player reads them. A game can write anything there.

#![allow(clippy::unwrap_used)]

use bytemuck::bytes_of;
use game_interface::description::{Column, Description, Kind, Role, Table};
use game_interface::{RowId, VERSION};
use renderer::{Overlay, Scene};
use runtime::{Source, Tables, Values};
use stage::{Looks, Stage};

/// Longest text of a row, in bytes.
const TEXT: usize = 16;

#[derive(Clone)]
struct Line {
    text: Vec<u8>,
    at: [f32; 2],
    size: f32,
    player: u32,
}

fn line(text: impl AsRef<[u8]>) -> Line {
    let mut all = text.as_ref().to_vec();
    all.resize(TEXT, 0);
    Line { text: all, at: [0.5, 0.5], size: 0.05, player: 0 }
}

/// The bytes of each column.
struct Stored(Vec<RowId>, [Vec<u8>; 4]);
impl Source for Stored {
    fn ids(&self, _: usize) -> &[RowId] {
        &self.0
    }
    fn values(&self, _: usize, column: usize) -> Values<'_> {
        let size = [TEXT, 8, 4, 4][column];
        Values::new(&self.1[column], size, size)
    }
}

struct Reader {
    stage: Stage,
    overlay: Overlay,
}

impl Reader {
    fn new() -> Reader {
        Reader { stage: Stage::new(Looks::new(&mut Scene::new()).unwrap()), overlay: Overlay::default() }
    }

    /// How many letters player 1 can see after a tick with these lines, and what the author is told.
    fn read(&mut self, lines: &[Line]) -> (usize, Vec<String>) {
        let columns = [
            (Role::Words, Kind::Text, TEXT as u16),
            (Role::Screen, Kind::Vec2, 8),
            (Role::Size, Kind::F32, 4),
            (Role::Player, Kind::U32, 4),
        ];
        let column = |((role, kind, size), number)| Column {
            name: format!("{role:?}"),
            number,
            kind,
            size,
            role: Some(role),
            of: 0,
        };
        let columns = columns.into_iter().zip(1..).map(column).collect();
        let table = Table { name: "lines".into(), number: 1, marks: 0, columns };
        let description = Description { version: VERSION, ticks: 30, tables: vec![table] };
        let all = |bytes: fn(&Line) -> &[u8]| lines.iter().flat_map(bytes).copied().collect();
        let stored = Stored(
            (0..lines.len() as u32).map(|slot| RowId::new(slot, 1)).collect(),
            [all(|l| &l.text), all(|l| bytes_of(&l.at)), all(|l| bytes_of(&l.size)), all(|l| bytes_of(&l.player))],
        );
        self.stage.words(&Tables::new(&description, &stored), 1, &mut self.overlay).unwrap();
        (self.overlay.marks().len(), self.stage.take_notes())
    }
}

#[test]
fn a_player_reads_what_is_meant_for_them() {
    let mut reader = Reader::new();
    assert_eq!(reader.read(&[]), (0, vec![]));
    let [mine, others] = [1, 2].map(|player| Line { player, ..line("four") });
    assert_eq!(reader.read(&[line("Coins"), mine, others.clone(), line("")]), (9, vec![]));
    // Size and place count, and a line that is gone is not shown any more.
    let before = reader.overlay.marks()[0];
    assert_eq!(reader.read(&[Line { size: 0.1, at: [0.0, 1.0], ..line("Coins") }]), (5, vec![]));
    let after = reader.overlay.marks()[0];
    assert!(after.anchor == [0.0, 1.0] && (after.soft / before.soft - 2.0).abs() < 1e-4, "{before:?} {after:?}");
    assert_eq!(reader.read(&[others]), (0, vec![]));
}

#[test]
fn words_that_make_no_sense_are_not_shown() {
    let mut reader = Reader::new();
    // Text with the full length has no zero at its end.
    assert_eq!(reader.read(&[line([b'x'; TEXT])]).0, TEXT);

    let (shown, notes) = reader.read(&[line(b"abc\xFF\xFEdef"), line(b"\xFF"), line("good")]);
    assert_eq!(shown, 7);
    assert!(notes.len() == 1 && notes[0].contains("row 0") && notes[0].contains("UTF-8"), "{notes:?}");

    let bad = [f32::NAN, 0.0, -1.0, 1e9].map(|size| Line { size, ..line("bad") });
    let far = [f32::NAN, f32::INFINITY, -1e30].map(|x| Line { at: [x, 0.0], ..line("far") });
    let (shown, notes) = reader.read(&[&bad[..], &far, &[line("good")]].concat());
    assert_eq!(shown, 4);
    assert!(notes.len() == 1 && notes[0].contains("cannot be shown"), "{notes:?}");

    let (shown, notes) = reader.read(&vec![line("flood"); 100_000]);
    assert!(shown == Overlay::MOST && notes.len() == 1 && notes[0].contains("too many"), "{shown} {notes:?}");
}
