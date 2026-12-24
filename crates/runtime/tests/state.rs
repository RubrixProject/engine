//! Saving, continuing, and changing the code of a running game.
#![allow(clippy::unwrap_used)]

use bytemuck::Pod;
use runtime::*;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Mutex, OnceLock, PoisonError},
};
use test_games::{Build, sample, sample_as};

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| Engine::new(Settings::default()).unwrap())
}
fn new(name: &str) -> Game {
    static ALL: Mutex<BTreeMap<String, Code>> = Mutex::new(BTreeMap::new());
    let mut all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
    let code = all.entry(name.into()).or_insert_with(|| engine().compile(&sample(name)).unwrap());
    Game::new(code).unwrap()
}
fn started(name: &str, argument: &str) -> Game {
    let mut game = new(name);
    game.start(&Start { seed: 5, argument: argument.into() }).unwrap();
    game
}
fn save(game: &Game) -> Checkpoint {
    let mut checkpoint = Checkpoint::default();
    game.checkpoint(&mut checkpoint).unwrap();
    checkpoint
}
fn run(game: &mut Game, ticks: usize) {
    (0..ticks).for_each(|_| game.tick(&Inbox::new()).unwrap());
}

// ---- Same code ----

#[test]
fn a_restored_game_continues_bit_for_bit() {
    let inbox = |tick: u64| {
        let mut inbox = Inbox::new();
        let turn = tick as f32 * 0.05;
        inbox.input(Input { player: 1, buttons: (tick / 9 % 2) as u32, axes: [turn.cos(), turn.sin(), 0.0, 0.0] });
        inbox
    };
    let mut original = started("arena", "units=1000");
    (1..=150).for_each(|t| original.tick(&inbox(t)).unwrap());
    // On its way to another process, as the supervisor does it.
    let mut bytes = Vec::new();
    save(&original).write_to(&mut bytes).unwrap();
    let saved = Checkpoint::from_bytes(&bytes).unwrap();
    assert_eq!((bytes.len(), saved.tick()), (saved.byte_len(), 150));

    let mut copy = new("arena");
    copy.restore(&saved).unwrap();
    let mut commands = 0;
    for tick in 151..=750 {
        original.tick(&inbox(tick)).unwrap();
        copy.tick(&inbox(tick)).unwrap();
        assert!(original.digest() == copy.digest(), "different after tick {tick}");
        commands += original.commands().accepted().len();
    }
    assert!(commands > 1000);
    assert!(save(&original) == save(&copy), "even the memory outside tables is the same");
}

#[test]
fn a_checkpoint_fits_only_its_own_code_and_state() {
    let saved = save(&started("counter", ""));
    assert!(new("village").restore(&saved).unwrap_err().message.contains("belongs to other code"));
    let mut running = started("counter", "");
    assert!(running.restore(&saved).unwrap_err().message.contains("running already"));
    assert!(new("counter").checkpoint(&mut Checkpoint::default()).unwrap_err().message.contains("not started"));
}

/// The bytes come from the game process, so they can be anything.
#[test]
fn a_damaged_checkpoint_is_an_error_and_never_a_crash() {
    let mut bytes = Vec::new();
    save(&started("village", "")).write_to(&mut bytes).unwrap();
    for length in [0, 10, 63, bytes.len() - 1] {
        assert!(Checkpoint::from_bytes(&bytes[..length]).is_err());
    }
    let mut random = 1u32;
    let mut next = |below: usize| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 8) as usize % below
    };
    let (mut refused, description) = (0, Description::of_module(&sample("village")).unwrap());
    for _ in 0..60 {
        let mut damaged = bytes.clone();
        // Outbox address, then anywhere in the used part of the memory.
        damaged[4 + next(4)] ^= 1 << next(8);
        (0..2000).for_each(|_| damaged[64 + (1 << 20) + next(20_000)] = next(256) as u8);
        let damaged = Checkpoint::from_bytes(&damaged).unwrap();
        let mut game = new("village");
        refused += usize::from(game.restore(&damaged).is_err());
        refused += usize::from(new("village_2").reload(&description, &damaged).is_err());
    }
    assert!(refused > 100, "{refused}");
}

// ---- Changed code ----

/// All values of a column with the id of their row.
fn values<T: Pod>(game: &Game, table: &str, column: &str) -> HashMap<u64, T> {
    game.with_tables(|t| {
        let table = t.get(table).unwrap_or_else(|| panic!("no table {table}"));
        let values = table.column(column).unwrap().read::<T>().unwrap();
        table.ids().iter().map(|id| id.0).zip(values).collect()
    })
}
/// Loads another version and continues there.
fn change(old: &Game, new_code: &str) -> (Game, Vec<Note>) {
    let mut game = new(new_code);
    let notes = game.reload(old.code().description(), &save(old)).unwrap();
    assert_eq!(game.current_tick(), old.current_tick());
    (game, notes)
}
fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap().trim_end_matches('\0')
}

#[test]
fn with_unchanged_tables_everything_stays() {
    let mut old = started("village", "");
    run(&mut old, 100);
    let (mut same, notes) = change(&old, "village");
    assert_eq!((notes, same.digest()), (vec![], old.digest()));

    let (mut tidied, notes) = change(&old, "village_tidied");
    assert_eq!(notes, []);
    assert_eq!(values::<[f32; 3]>(&tidied, "Villager", "pos"), values(&old, "Villager", "pos"));
    assert_eq!(values::<[u8; 8]>(&tidied, "Villager", "name"), values(&old, "Villager", "name"));
    assert_eq!(values::<u64>(&tidied, "House", "owner"), values(&old, "House", "owner"));
    assert_eq!(values::<u32>(&tidied, "Rumour", "age").len(), 10);

    // Both run on, each with its own code. New rows never get an id that was used before.
    let before = values::<u32>(&old, "Villager", "gold");
    run(&mut same, 200);
    run(&mut tidied, 1);
    assert_eq!(values::<u32>(&tidied, "Villager", "gold"), before.iter().map(|(id, v)| (*id, v + 100)).collect());
    let highest = before.keys().map(|id| id >> 32).max().unwrap();
    let later = values::<u32>(&same, "Villager", "gold");
    assert!(later.keys().any(|id| !before.contains_key(id)));
    assert!(later.keys().all(|id| before.contains_key(id) || id >> 32 > highest));
}

#[test]
fn every_kind_of_change_does_what_the_specification_says() {
    let mut old = started("village", "");
    run(&mut old, 100);
    let (mut new, notes) = change(&old, "village_2");
    let notes: Vec<String> = notes.iter().map(ToString::to_string).collect();
    assert_eq!(
        notes,
        [
            "Villager.health: changed from U8 to F32, values kept",
            "Villager.coins: changed from U32 to U64, values kept",
            "Villager.mood: removed",
            "Villager.name: changed from Text<8> to Text<16>, values kept",
            "Villager.direction: changed from I16 to Vec2, has its default. Use migrate() to calculate it from the old values",
            "Villager.hunger: new, has its default",
            "Rumour: table removed, with 10 rows",
            "Tree: new table, empty",
        ]
    );
    let person = |column| values::<f32>(&new, "Person", column);
    // Moved, renamed, converted: every row has its own old value.
    assert_eq!(values::<[f32; 3]>(&new, "Person", "pos"), values(&old, "Villager", "pos"));
    let health = values::<u8>(&old, "Villager", "health");
    assert_eq!(person("health"), health.iter().map(|(id, v)| (*id, f32::from(*v))).collect());
    let gold = values::<u32>(&old, "Villager", "gold");
    assert_eq!(values::<u64>(&new, "Person", "coins"), gold.iter().map(|(id, v)| (*id, u64::from(*v))).collect());
    let (long, short) = (values::<[u8; 16]>(&new, "Person", "name"), values::<[u8; 8]>(&old, "Villager", "name"));
    assert!(long.iter().all(|(id, name)| text(name) == text(&short[id])));
    assert!(long.values().any(|name| text(name) == "Zoë"));
    // New field: the default 0.25, and `migrate` added 1 - mood.
    let mood = values::<f32>(&old, "Villager", "mood");
    assert_eq!(person("hunger"), mood.iter().map(|(id, mood)| (*id, 0.25 + 1.0 - mood)).collect());
    // Not convertible: `migrate` calculated it.
    let (quarters, direction) =
        (values::<i16>(&old, "Villager", "direction"), values::<[f32; 2]>(&new, "Person", "direction"));
    assert!(direction.iter().all(|(id, d)| (d[0] - (f32::from(quarters[id]) * 1.570_796_4).cos()).abs() < 1e-6));
    // References between tables still find their rows.
    assert_eq!(values::<u64>(&new, "House", "owner"), values(&old, "House", "owner"));
    assert_eq!(values::<[f32; 3]>(&new, "Tree", "pos").len(), 1);
    assert_eq!(new.take_log().0[0].text, "20 people moved over in tick 100");

    run(&mut new, 100);
    // And back again: what fits returns, the rest has its default.
    let (back, notes) = change(&new, "village");
    assert!(notes.contains(&Note::Reset { field: "Person.gold".into(), from: "U64".into(), to: "U32".into() }));
    assert!(values::<u32>(&back, "Villager", "gold").values().all(|gold| *gold == 0));
    assert_eq!(values::<[f32; 3]>(&back, "Villager", "pos"), values(&new, "Person", "pos"));
}

#[test]
fn saves_of_the_old_version_load_in_the_new_one() {
    // A save is a checkpoint that waited longer. Nothing of the old program is left except its description.
    let mut old = started("village", "");
    run(&mut old, 30);
    let (mut bytes, description) = (Vec::new(), Description::of_module(&sample("village")).unwrap());
    save(&old).write_to(&mut bytes).unwrap();
    drop(old);
    let mut new = new("village_2");
    new.reload(&description, &Checkpoint::from_bytes(&bytes).unwrap()).unwrap();
    assert_eq!(values::<f32>(&new, "Person", "health").len(), 20);
}

// ---- Failures ----

#[test]
fn a_failed_tick_leaves_nothing_behind() {
    for fault in ["panic", "recurse", "grow", "abort"] {
        let mut game = started("faulty", &format!("{fault} in tick 3"));
        run(&mut game, 2);
        let saved = save(&game);
        let error = game.tick(&Inbox::new()).unwrap_err();
        assert!(error.message.starts_with("tick 3: "), "{error}");
        assert!(game.checkpoint(&mut Checkpoint::default()).is_err());

        let mut again = new("faulty");
        again.restore(&saved).unwrap();
        // Half of the numbers were 3 already when the tick failed.
        assert!(values::<u32>(&again, "Number", "value").values().all(|v| *v == 2));
        assert_eq!(again.tick(&Inbox::new()).unwrap_err(), error, "the same tick fails in the same way");
    }
}

#[test]
fn if_migrate_fails_the_old_version_can_continue() {
    let mut old = started("faulty", "panic in migrate");
    run(&mut old, 5);
    let saved = save(&old);
    let mut new = new("faulty");
    let error = new.reload(old.code().description(), &saved).unwrap_err();
    assert!(error.kind == ErrorKind::Panicked && error.message.starts_with("migrate: "), "{error}");
    run(&mut old, 5);
}

/// What an author sees who made a mistake: which file, which line, which function.
#[test]
fn development_builds_say_where_the_mistake_is() {
    let limits = Limits { call: std::time::Duration::from_millis(100), ..Limits::default() };
    let engine = Engine::new(Settings { mode: Mode::Development, limits, ..Settings::default() }).unwrap();
    let code = engine.compile(&sample_as("faulty", Build::Development)).unwrap();
    let source =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../sdk/samples/faulty/src/lib.rs"));
    let source = source.unwrap();
    // A line inside the function, whatever is changed above it.
    let lines = |function: &str| {
        let first = source.lines().position(|l| l.starts_with(&format!("fn {function}("))).unwrap() + 1;
        first..=first + source.lines().skip(first).position(|l| l == "}").unwrap() + 1
    };
    let fails = |fault: &str, during: &str| {
        let argument = format!("{fault} in {}", if during == "tick 1" { during } else { "start" });
        let start = Start { argument, ..Start::default() };
        let mut game = Game::new(&code).unwrap();
        game.start(&start).and_then(|()| game.tick(&Inbox::new())).unwrap_err()
    };
    for (fault, function, kind, words) in [
        ("loop", "endless", ErrorKind::TimedOut, "did not finish within 100ms. An endless loop?"),
        ("panic", "give_up", ErrorKind::Panicked, "index out of bounds: the len is 3 but the index is 7"),
        ("recurse", "dig", ErrorKind::Trapped, "the stack of the game is full"),
        ("grow", "eat", ErrorKind::OutOfMemory, "Its limit is 256 MB"),
        ("abort", "stop", ErrorKind::Trapped, "unreachable"),
    ] {
        for during in ["start", "tick 1"] {
            let error = fails(fault, during);
            assert!(error.kind == kind && error.message.contains(words), "{fault}: {error}");
            assert!(error.message.starts_with(&format!("{during}: ")), "{error}");
            let named = lines(function).any(|n| error.message.contains(&format!("lib.rs:{n} in faulty::{function}")));
            assert!(named, "{function} at {:?} is not in: {error}", lines(function));
        }
    }
}
