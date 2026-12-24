//! Modules that lie, break off, or take too much. Each breaks one thing of a good module.
//!
//! What a game can only do to its own process (never answering, crashing the program) is tested
//! in the `supervisor` crate.
#![allow(clippy::unwrap_used)]

use game_interface::{command::*, live::LiveColumn, records};
use runtime::*;
use std::time::Duration;
use test_games::Raw;

fn engine(mode: Mode) -> Engine {
    let limits = Limits { memory: 4 << 20, call: Duration::from_millis(200), ..Limits::default() };
    Engine::new(Settings { mode, limits, ..Settings::default() }).unwrap()
}

/// Loads, starts and ticks once. Returns the first error.
fn play(engine: &Engine, module: &[u8]) -> Result<Game, GameError> {
    let mut game = Game::new(&engine.compile(module)?)?;
    game.start(&Start::default())?;
    game.tick(&Inbox::new())?;
    Ok(game)
}

/// Expects that this module fails with an error of this kind and these words.
#[track_caller]
fn fails(raw: &Raw, kind: ErrorKind, words: &str) {
    match play(&engine(Mode::Development), &raw.build()) {
        Ok(_) => panic!("nothing was wrong, but expected: {words}"),
        Err(e) => assert!(
            e.kind == kind && e.message.contains(words),
            "expected {kind:?} with \"{words}\", got {:?}: {}",
            e.kind,
            e.message
        ),
    }
}
fn change(change: impl FnOnce(&mut Raw)) -> Raw {
    let mut raw = Raw::default();
    change(&mut raw);
    raw
}

#[test]
fn the_unchanged_module_is_fine() {
    let game = play(&engine(Mode::Development), &Raw::default().build()).unwrap();
    assert_eq!(game.with_tables(|t| t.get("unit").unwrap().rows()), 4);
}

#[test]
fn endless_loops_end_and_say_where() {
    let endless = "(loop $l (br $l))";
    for (raw, during) in [
        (change(|r| r.start = endless.into()), "start: "),
        (change(|r| r.tick = endless.into()), "tick 1: "),
        (change(|r| r.reserve = endless.into()), "start: "),
        (change(|r| r.extra = format!("(func $m {endless}) (start $m)")), "loading: "),
    ] {
        fails(&raw, ErrorKind::TimedOut, during);
        fails(&raw, ErrorKind::TimedOut, "did not finish within 200ms");
    }
}

#[test]
fn memory_has_a_limit() {
    let grow = "(loop $l (drop (memory.grow (i32.const 16))) (br $l))";
    fails(&change(|r| r.tick = grow.into()), ErrorKind::OutOfMemory, "wanted 5 MB of memory. Its limit is 4 MB");
    fails(&change(|r| r.memory = "100".into()), ErrorKind::OutOfMemory, "Its limit is 4 MB");
}

#[test]
fn endless_recursion_ends() {
    fails(
        &change(|r| r.tick = "(drop (call $tick (i32.const 0)))".into()),
        ErrorKind::Trapped,
        "stack of the game is full",
    );
}

#[test]
fn a_trap_in_the_middle_of_a_tick_leaves_the_checkpoint_usable() {
    // Writes to the first position, then fails in the second tick.
    let raw = change(|r| {
        r.extra = "(global $n (mut i32) (i32.const 0))".into();
        r.tick = format!(
            "(f32.store (i32.const {0}) (f32.add (f32.load (i32.const {0})) (f32.const 1)))
             (if (i32.eq (i32.load (i32.const {1})) (i32.const 77)) (then unreachable))
             (i32.store (i32.const {1}) (i32.const 77))",
            Raw::POS,
            0x80
        );
    });
    let code = engine(Mode::Release).compile(&raw.build()).unwrap();
    let x = |game: &Game| {
        game.with_tables(|t| t.get("unit").unwrap().column("pos").unwrap().slice::<[f32; 3]>().unwrap()[0][0])
    };
    let mut game = Game::new(&code).unwrap();
    game.start(&Start::default()).unwrap();
    game.tick(&Inbox::new()).unwrap();
    let mut saved = Checkpoint::default();
    game.checkpoint(&mut saved).unwrap();

    let error = game.tick(&Inbox::new()).unwrap_err();
    assert!(error.kind == ErrorKind::Trapped && error.message.starts_with("tick 2: "), "{error}");
    assert_eq!(x(&game), 2.0, "the memory is half changed, as expected");
    assert!(game.checkpoint(&mut Checkpoint::default()).is_err(), "nobody may save this");
    assert!(game.tick(&Inbox::new()).unwrap_err().message.contains("has failed"));
    assert!(game.commands().accepted().is_empty());

    let mut again = Game::new(&code).unwrap();
    again.restore(&saved).unwrap();
    assert_eq!((x(&again), again.current_tick()), (1.0, 1));
}

#[test]
fn wrong_places_are_refused() {
    use ErrorKind::BadOutput;
    let end = 4 * 0x10000;
    let cases: Vec<(Raw, &str)> = vec![
        (change(|r| r.table.rows = u32::MAX), "4294967295 rows are more than the limit"),
        (change(|r| r.table.ids = end - 8), "row ids: 4 rows from 0x3fff8 end outside the memory"),
        (change(|r| r.table.ids = Raw::IDS + 4), "row ids: the address 0x1004 is not a multiple of 8"),
        (change(|r| r.columns[0].values = u32::MAX - 3), "field pos: 4 rows from 0xfffffffc end outside"),
        (change(|r| r.columns[0].values = Raw::POS + 2), "field pos: the address 0x2002 is not a multiple of 4"),
        (change(|r| r.columns[0].stride = u32::MAX - 3), "field pos: 4 rows from 0x2000 end outside"),
        (change(|r| r.columns[0].stride = 8), "a distance of 8 bytes does not fit values of 12 bytes"),
        (change(|r| r.columns[2].stride = 6), "a distance of 6 bytes does not fit"),
        (change(|r| r.columns[2].stride = 0), "a distance of 0 bytes does not fit"),
        (change(|r| r.columns[2].values = Raw::POS + 4), "unit.pos and unit.hp overlap"),
        (change(|r| r.columns[1].values = Raw::IDS + 3), "the row ids of unit and unit.alive overlap"),
        (change(|r| r.table.columns = end), "field pos: its entry is outside the memory"),
        (change(|r| r.table.columns = u32::MAX), "field pos: its entry is outside the memory"),
        (change(|r| r.table.column_count = 2), "has 3 fields but shows 2"),
        (change(|r| r.outbox.table_count = 7), "describes 1 tables but shows 7"),
        (change(|r| r.outbox.tables = end - 4), "table unit: its entry is outside the memory"),
        (change(|r| r.outbox.command_bytes = u32::MAX), "bytes of commands in one tick are more than the limit"),
        (
            change(|r| (r.outbox.commands, r.outbox.command_bytes) = (end - 8, 16)),
            "the commands at 0x3fff8 with 16 bytes are outside",
        ),
    ];
    for (raw, words) in cases {
        fails(&raw, BadOutput, words);
    }
    // Addresses that the functions themselves return.
    let wrong = |from: &str, to: &str| wat::parse_str(Raw::default().text().replace(from, to)).unwrap();
    let error = |module: Vec<u8>| play(&engine(Mode::Release), &module).err().unwrap().message;
    assert!(
        error(wrong("(i32.const 256))\n(func $tick", "(i32.const -2))\n(func $tick"))
            .contains("the outbox at 0xfffffffe")
    );
    assert!(error(wrong(&format!("(i32.const {})", Raw::INBOX), "(i32.const -16)")).contains("the room for"));
}

#[test]
fn whole_rows_side_by_side_are_no_overlap() {
    // pos at 0, alive at 12, hp at 16, next row after 20 bytes
    let raw = change(|r| r.columns = [0, 12, 16].map(|at| LiveColumn { values: Raw::POS + at, stride: 20 }));
    let game = play(&engine(Mode::Release), &raw.build()).unwrap();
    game.with_tables(|t| {
        let hp = t.get("unit").unwrap().column("hp").unwrap();
        assert!(hp.slice::<f32>().is_none() && hp.read::<f32>().unwrap().count() == 4);
    });
}

#[test]
fn without_rows_addresses_do_not_matter() {
    let raw = change(|r| {
        r.table.rows = 0;
        r.table.ids = 3;
        r.columns = [LiveColumn { values: u32::MAX, stride: 0 }; 3];
    });
    play(&engine(Mode::Release), &raw.build()).unwrap();
}

#[test]
fn wrong_values_are_refused_with_table_field_and_row() {
    use ErrorKind::BadOutput;
    let store = |at: u32, value: &str| change(|r| r.tick = format!("(i32.store (i32.const {at}) (i32.const {value}))"));
    let infinite = "0x7f800000";
    fails(
        &store(Raw::POS + 2 * 12 + 4, infinite),
        BadOutput,
        "table unit, field pos, row 2: [0.0, inf, 0.0] is not finite",
    );
    fails(&store(Raw::POS, "0x7fc00000"), BadOutput, "field pos, row 0: [NaN, 0.0, 0.0] is not finite");
    fails(&store(Raw::ALIVE, "0x00020000"), BadOutput, "field alive, row 2: a bool must be 0 or 1");
    let aside = change(|r| {
        r.columns = [0, 12, 16].map(|at| LiveColumn { values: Raw::POS + at, stride: 20 });
        r.tick = format!("(i32.store (i32.const {}) (i32.const {infinite}))", Raw::POS + 3 * 20 + 8);
    });
    fails(&aside, BadOutput, "field pos, row 3: [0.0, 0.0, inf] is not finite");
    // hp is a plain number, so everything is allowed.
    play(&engine(Mode::Release), &store(Raw::HP, infinite).build()).unwrap();

    fails(&change(|r| r.ids[1] = 1), BadOutput, "table unit, row 1: the row id 0x1 is not valid");
    fails(&change(|r| r.ids[3] = 9 << 32 | 1), BadOutput, "row 3: another row has the same id slot 1");
    fails(&change(|r| r.ids[3] = 9 << 32 | 0xffff_ffff), BadOutput, "row 3: the row id 0x9ffffffff is not valid");
}

fn commands(add: impl FnOnce(&mut Vec<u8>)) -> Raw {
    let mut list = Vec::new();
    add(&mut list);
    change(|r| r.set_commands(list))
}
fn end(list: &mut Vec<u8>, code: u32) {
    records::append(list, command::kinds::END, &[bytemuck::bytes_of(&End { code, reserved: 0 })]);
}
use game_interface::command;

#[test]
fn one_bad_command_does_not_lose_the_others() {
    // A good sound, then: unknown, too long, wrong length, wrong value, then a good sound again.
    let sound = |volume| Sound { sound: 1, position: [0.0; 3], volume };
    let raw = commands(|list| {
        records::append(list, command::kinds::SOUND, &[bytemuck::bytes_of(&sound(0.25))]);
        records::append(list, 4711, &[&[1, 2, 3]]);
        records::append(list, command::kinds::SOUND, &[&vec![0; MAX_PAYLOAD + 1]]);
        records::append(list, command::kinds::SOUND, &[&[0; 4]]);
        records::append(list, command::kinds::SOUND, &[bytemuck::bytes_of(&sound(f32::NAN))]);
        records::append(list, command::kinds::SOUND, &[bytemuck::bytes_of(&sound(0.75))]);
    });
    let mut game = Game::new(&engine(Mode::Release).compile(&raw.build()).unwrap()).unwrap();
    game.start(&Start::default()).unwrap();
    let volumes: Vec<f32> =
        game.commands().accepted().iter().map(|c| if let Command::Sound(s) = c { s.volume } else { -1.0 }).collect();
    assert_eq!(volumes, [0.25, 0.75]);
    let refused: Vec<String> = game.commands().refused().iter().map(ToString::to_string).collect();
    assert_eq!(refused.len(), 4);
    for (text, words) in refused.iter().zip([
        "does not know command 4711",
        "longer than the limit",
        "sound: has 4 bytes instead of 24",
        "sound: volume is not a usable value",
    ]) {
        assert!(text.contains(words), "{text}");
    }
    game.tick(&Inbox::new()).unwrap();
}

#[test]
fn a_broken_list_of_commands_is_an_error() {
    let mut raw = commands(|list| {
        end(list, 0);
        end(list, 0);
    });
    let good = raw.commands.clone();
    raw.set_commands(good[..good.len() - 4].to_vec());
    fails(
        &raw,
        ErrorKind::BadOutput,
        "the list of commands is broken: the record at byte 16 needs 16 bytes, but only 12 are left",
    );
    raw.set_commands(good);
    raw.commands[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
    fails(&raw, ErrorKind::BadOutput, "the list of commands is broken");
}

#[test]
fn a_flood_of_bad_commands_is_only_counted() {
    let raw = commands(|list| (0..10_000).for_each(|_| records::append(list, 99, &[])));
    let raw = Raw { memory: "8".into(), ..raw };
    let mut game = Game::new(&engine(Mode::Release).compile(&raw.build()).unwrap()).unwrap();
    game.start(&Start::default()).unwrap();
    assert_eq!((game.commands().refused().len(), game.commands().refused_count()), (8, 10_000));
}

#[test]
fn an_ended_game_is_not_called_again() {
    let mut game = Game::new(&engine(Mode::Release).compile(&commands(|l| end(l, 3)).build()).unwrap()).unwrap();
    game.start(&Start::default()).unwrap();
    assert_eq!(game.ended(), Some(3));
    assert!(game.tick(&Inbox::new()).unwrap_err().message.contains("has ended"));
}

#[test]
fn modules_that_want_more_than_the_interface_are_refused() {
    let import = |text: &str| change(|r| r.imports = text.into());
    for (raw, words) in [
        (
            import(r#"(import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))"#),
            "imports \"wasi_snapshot_preview1.fd_write\"",
        ),
        (import(r#"(import "engine" "open_file" (func))"#), "imports \"engine.open_file\""),
        (import(r#"(import "engine" "log" (func (param i32)))"#), "does not fit the interface"),
        (import(r#"(import "engine" "log" (global i32))"#), "does not fit the interface"),
        (change(|r| r.memory = "1 2 shared".into()), "not valid"),
        (change(|r| r.memory = "i64 1".into()), "not valid"),
        (change(|r| r.extra = "(memory 1)".into()), "not valid"),
        (
            change(|r| {
                r.extra = "(func (param v128) (result v128) (i32x4.relaxed_trunc_f32x4_s (local.get 0)))".into()
            }),
            "not valid",
        ),
        (change(|r| r.extra = "(func (result i32) (return_call $tick (i32.const 0)))".into()), "not valid"),
    ] {
        fails(&raw, ErrorKind::Refused, words);
    }
    let without =
        |export: &str| wat::parse_str(Raw::default().text().replace(&format!("(export \"{export}\")"), "")).unwrap();
    for name in ["memory", "reserve", "start", "tick"] {
        let error = engine(Mode::Release).compile(&without(name)).err().unwrap();
        assert!(error.message.contains(&format!("\"{name}\"")), "{error}");
    }
    engine(Mode::Release).compile(&without("migrate")).unwrap();
}

#[test]
fn damaged_and_enormous_modules_are_refused() {
    let engine = engine(Mode::Release);
    let good = Raw::default().build();
    // Wrong bytes everywhere: an error or a working module, never a crash.
    for at in (0..good.len()).step_by(11) {
        let mut bad = good.clone();
        bad[at] ^= 0x55;
        if let Ok(code) = engine.compile(&bad) {
            let _ = Game::new(&code);
        }
        // A module may lose its last sections and still be complete, but it must not break anything.
        let _ = engine.compile(&good[..at]);
    }
    assert!(engine.compile(&good[..good.len() / 2]).is_err());
    let error = engine.compile(&vec![0; (32 << 20) + 1]).err().unwrap();
    assert!(error.message.contains("more than the limit of 33554432"), "{error}");
}

#[test]
fn a_flood_of_log_lines_is_cut_off() {
    let raw = change(|r| {
        r.imports = r#"(import "engine" "log" (func $log (param i32 i32 i32)))"#.into();
        r.extra = r#"(data (i32.const 0x6000) "hello \1b[31m")"#.into();
        r.tick = "(local $n i32) (loop $l (call $log (i32.const 1) (i32.const 0x6000) (i32.const 11))
                  (br_if $l (i32.lt_u (local.tee $n (i32.add (local.get $n) (i32.const 1))) (i32.const 100000))))
                  (call $log (i32.const 1) (i32.const -5) (i32.const 1000000))"
            .into();
    });
    let mut game = play(&engine(Mode::Release), &raw.build()).unwrap();
    let (lines, dropped) = game.take_log();
    assert_eq!((lines[0].level, lines[0].text.as_str()), (Level::Error, "hello \u{fffd}[31m"));
    assert_eq!((lines.len(), lines.len() + dropped), ((16 << 10) / 27, 100_001));
    game.tick(&Inbox::new()).unwrap();
    assert_eq!(game.take_log().0.len(), (16 << 10) / 27, "every call has its own limit");
}

/// A healthy game in the same program keeps going while others fail.
#[test]
fn a_healthy_game_does_not_notice() {
    let engine = engine(Mode::Development);
    let healthy = engine.compile(&test_games::sample("counter")).unwrap();
    let mut game = Game::new(&healthy).unwrap();
    game.start(&Start::default()).unwrap();
    for (n, bad) in ["unreachable", "(loop $l (br $l))", "(drop (call $tick (i32.const 0)))"].iter().enumerate() {
        play(&engine, &change(|r| r.tick = (*bad).into()).build()).err().unwrap();
        game.tick(&Inbox::new()).unwrap();
        assert_eq!(game.current_tick(), n as u64 + 1);
    }
}
