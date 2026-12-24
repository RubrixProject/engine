//! From source code to a value the engine reads.
#![allow(clippy::unwrap_used)]

use game_interface::VERSION;
use runtime::*;
use test_games::{Raw, describe, sample, unit_table};

#[test]
fn the_engine_reads_what_the_counter_counts() {
    let code = Engine::new(Settings::default()).unwrap().compile(&sample("counter")).unwrap();
    let mut game = Game::new(&code).unwrap();
    game.start(&Start::default()).unwrap();
    let value = |game: &Game| {
        game.with_tables(|t| t.get("Counter").unwrap().column("value").unwrap().slice::<u32>().unwrap().to_vec())
    };
    assert_eq!(value(&game), [0]);
    for tick in 1..=100 {
        game.tick(&Inbox::new()).unwrap();
        assert_eq!(value(&game), [tick]);
    }
}

#[test]
fn the_tables_are_known_before_anything_runs() {
    let description = Description::of_module(&sample("counter")).unwrap();
    assert_eq!(description.tables.len(), 1);
    assert_eq!((description.tables[0].name.as_str(), description.tables[0].columns[0].kind), ("Counter", Kind::U32));
}

fn refused(module: &[u8]) -> String {
    match Engine::new(Settings::default()).unwrap().compile(module) {
        Ok(_) => panic!("the module was accepted"),
        Err(e) => {
            assert_eq!(e.kind, ErrorKind::Refused);
            e.message
        }
    }
}
#[track_caller]
fn has(message: &str, words: &str) {
    assert!(message.contains(words), "expected \"{words}\" in: {message}");
}

#[test]
fn a_wrong_version_or_a_broken_description_is_refused_with_a_clear_message() {
    let good = Raw::default();
    Engine::new(Settings::default()).unwrap().compile(&good.build()).unwrap();

    let mut other_version = good.clone();
    other_version.description[0] = 9;
    let (minor, ours) = (VERSION.minor, VERSION);
    let words = format!("made for version 9.{minor} of the game interface, and this engine runs version {ours}");
    has(&refused(&other_version.build()), &words);

    let mut cut = good.clone();
    cut.description.truncate(40);
    has(&refused(&cut.build()), "damaged");

    let twice = Raw { description: describe(&[unit_table(), unit_table()]), ..good.clone() };
    has(&refused(&twice.build()), "its number is zero or used twice");

    has(&refused(&wat::parse_str("(module)").unwrap()), "does not describe a game");
    has(&refused(b"MZ this is a program"), "not a WebAssembly module");
}
