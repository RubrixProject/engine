//! Real games in real processes: hostile ones, killed ones, changed ones.
#![allow(clippy::unwrap_used)]

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};
use supervisor::*;
use test_games::{Build, Raw, sample, sample_as};

/// Every test has a folder of its own, so they cannot use each other's compiled code.
fn folder(test: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("supervised").join(test)
}
fn setup(test: &str) -> Setup {
    let _ = std::fs::remove_dir_all(folder(test).join("code"));
    let mut setup = Setup::new(env!("CARGO_BIN_EXE_game-host"), folder(test));
    setup.programs = folder("programs"); // one copy is enough for all
    setup.protect = if cfg!(windows) { Protect::FullyAndLeaveNothing } else { Protect::Not };
    // Other tests keep the processor busy at the same time.
    setup.deadlines.tick = Duration::from_secs(20);
    setup.deadlines.start = Duration::from_secs(40);
    setup
}
/// The program for servers draws nothing. Whoever asks it for a picture gets an error, and the game goes on.
#[test]
fn nobody_answers_questions_on_a_server() {
    let supervisor = Supervisor::new(setup("questions")).unwrap();
    let mut game = supervisor.start("questions", sample("counter"), Start::default()).unwrap();
    ticked(game.tick(&Inbox::new()));
    let why = game.ask(b"a picture, please".to_vec(), Duration::from_secs(20)).unwrap_err();
    assert!(why.cause == Cause::Game && why.message.contains("nobody in it answers questions"), "{why:?}");
    assert!(matches!(game.tick(&Inbox::new()), Ok(Event::Restarted { tick: 0, .. })));
    assert_eq!(ticked(game.tick(&Inbox::new())).tick, 1);
}

/// On a computer that keeps the profile of a game, its companion prepares once. The one of servers has nothing to do,
/// which is an error that stops nobody.
#[test]
fn a_companion_prepares_only_before_the_first_start() {
    let start = |question: &str| {
        // Without the sandbox, because a permanent profile would stay on this computer.
        let mut setup = Setup { protect: Protect::Not, ..setup("prepares") };
        (setup.code, setup.prepare) = (folder("prepares").join("kept"), Some(question.into()));
        let supervisor = Supervisor::new(setup).unwrap();
        let mut game = supervisor.start("counter", sample("counter"), Start::default()).unwrap();
        ticked(game.tick(&Inbox::new()));
        game.loading().prepared.clone()
    };
    let _ = std::fs::remove_dir_all(folder("prepares").join("kept"));
    let why = start("a").unwrap().unwrap_err();
    assert!(why.cause == Cause::Game && why.message.contains("nothing to prepare"), "{why:?}");
    assert_eq!(start("a"), None);
    assert!(start("b").is_some(), "another question is something new");
}

fn argument(text: &str) -> Start {
    Start { seed: 5, argument: text.into(), scenery: None }
}
fn ticked(event: Result<Event, GaveUp>) -> Ticked {
    match event.unwrap() {
        Event::Ticked(t) => t,
        Event::Restarted { why, .. } => panic!("{why}"),
    }
}

/// The same game without any process, for comparison.
struct Plain(runtime::Game);
impl Plain {
    fn start(module: &[u8], start: &Start) -> Plain {
        let engine = runtime::Engine::new(runtime::Settings::default()).unwrap();
        let mut game = runtime::Game::new(&engine.compile(module).unwrap()).unwrap();
        let Start { seed, argument, .. } = start.clone();
        game.start(&runtime::Start { seed, argument }).unwrap();
        Plain(game)
    }
    fn tick(&mut self, inbox: &Inbox) -> [u8; 32] {
        self.0.tick(inbox).unwrap();
        self.0.digest()
    }
}

/// A healthy game that ticks on its own thread while `work` does terrible things.
fn while_a_healthy_game_runs(test: &str, work: impl FnOnce()) {
    let supervisor = Supervisor::new(setup(&format!("{test}-healthy"))).unwrap();
    let (module, start) = (sample("arena"), argument("units=100"));
    let mut healthy = supervisor.start("healthy", module.clone(), start.clone()).unwrap();
    let done = &AtomicBool::new(false);
    struct Finally<'a>(&'a AtomicBool);
    impl Drop for Finally<'_> {
        fn drop(&mut self) {
            self.0.store(true, Relaxed);
        }
    }
    std::thread::scope(|scope| {
        let healthy = scope.spawn(move || {
            let mut longest = Duration::ZERO;
            while !done.load(Relaxed) {
                let began = Instant::now();
                ticked(healthy.tick(&Inbox::new()));
                longest = longest.max(began.elapsed());
                std::thread::sleep(Duration::from_millis(3));
            }
            (healthy.current_tick(), healthy.look().unwrap().digest, longest)
        });
        {
            let _finally = Finally(done);
            work();
        }
        let (ticks, digest, longest) = healthy.join().unwrap();
        println!("{test}: the healthy game completed {ticks} ticks, the longest took {longest:?}");
        let mut alone = Plain::start(&module, &start);
        let last = (0..ticks).map(|_| alone.tick(&Inbox::new())).last();
        assert!(last == Some(digest), "it is not the game it would have been alone");
        assert!(longest < Duration::from_secs(2), "{longest:?}");
    });
}

/// Cases 1 to 4 and 10 of the list in the specification of phase 1, in a released build that has no
/// checks of its own against endless loops.
#[test]
fn hostile_games_end_with_a_clear_error() {
    let mut setup = setup("hostile");
    setup.deadlines.tick = Duration::from_millis(500);
    setup.deadlines.start = Duration::from_secs(3);
    setup.limits.memory = 32 << 20;
    setup.give_up_after = 2;
    setup.save_every = 1;
    let supervisor = Supervisor::new(setup).unwrap();
    let module = sample("faulty");
    supervisor.start("first", module.clone(), Start::default()).unwrap(); // compiles

    while_a_healthy_game_runs("hostile", || {
        let faults = [
            ("loop", Cause::Silent, "did not answer within"),
            ("panic", Cause::Game, "index out of bounds: the len is 3 but the index is 7"),
            ("recurse", Cause::Game, "the stack of the game is full"),
            ("grow", Cause::Game, "Its limit is 32 MB"),
            ("abort", Cause::Game, "unreachable"),
        ];
        std::thread::scope(|scope| {
            for (fault, cause, words) in faults {
                let (supervisor, module) = (&supervisor, &module);
                let right = move |e: &Failure, during: &str| {
                    let good = e.cause == cause && e.message.contains(words) && e.message.starts_with(during);
                    assert!(good, "{fault}, {during}: {e:?}");
                };
                scope.spawn(move || {
                    let start = argument(&format!("{fault} in start"));
                    right(&supervisor.start(fault, module.clone(), start).err().unwrap(), "start: ");
                });
                scope.spawn(move || {
                    // A trap after half of the numbers were changed.
                    let start = argument(&format!("{fault} in tick 4"));
                    let mut game = supervisor.start(fault, module.clone(), start).unwrap();
                    let gave_up = loop {
                        match game.tick(&Inbox::new()) {
                            Ok(Event::Restarted { why, .. }) => right(&why, "tick 4: "),
                            Ok(Event::Ticked(t)) => assert!(t.tick < 4),
                            Err(gave_up) => break gave_up,
                        }
                    };
                    right(&gave_up.last, "tick 4: ");
                });
                scope.spawn(move || {
                    let start = argument(&format!("{fault} in migrate"));
                    let mut game = supervisor.start(fault, module.clone(), start).unwrap();
                    (0..3).for_each(|_| drop(ticked(game.tick(&Inbox::new()))));
                    let other = [module.as_slice(), &[0, 2, 1, b'x']].concat(); // an empty section more
                    let error = game.change(other).unwrap_err();
                    let during = if cause == Cause::Silent { "start: " } else { "migrate: " };
                    right(&error, during);
                    // The old version does not notice.
                    assert_eq!(ticked(game.tick(&Inbox::new())).tick, 4);
                });
            }
            scope.spawn(|| {
                let start = argument("flood in tick 2");
                let mut game = supervisor.start("flood", module.clone(), start).unwrap();
                ticked(game.tick(&Inbox::new()));
                let log = ticked(game.tick(&Inbox::new())).log;
                assert!(log.lines.len() < 2000 && log.lines.len() + log.dropped as usize == 200_000);
            });
        });
    });
}

/// Cases 5 to 9: modules made by hand, because the SDK does not let anybody do this.
#[test]
fn modules_that_lie_are_refused() {
    let mut setup = setup("lies");
    setup.give_up_after = 1;
    let supervisor = Supervisor::new(setup).unwrap();
    let raw = |change: fn(&mut Raw)| {
        let mut raw = Raw::default();
        change(&mut raw);
        raw
    };
    let infinite = |r: &mut Raw| r.tick = format!("(f32.store (i32.const {}) (f32.const inf))", Raw::POS);
    let command = |r: &mut Raw| r.set_commands(vec![1, 0, 0, 0, 0xff, 0xff, 0xff, 0x7f]);
    while_a_healthy_game_runs("lies", || {
        for (module, words) in [
            (raw(|r| r.table.rows = u32::MAX).build(), "4294967295 rows are more than the limit"),
            (raw(|r| r.columns[0].values = u32::MAX - 3).build(), "end outside the memory"),
            (raw(|r| r.columns[0].values += 1).build(), "is not a multiple of 4"),
            (raw(|r| r.columns[2].values = Raw::POS).build(), "overlap"),
            (raw(command).build(), "the list of commands is broken"),
            (raw(|r| r.description[2] = 9).build(), "made for version 0.9"),
            (raw(|r| r.imports = r#"(import "engine" "open" (func))"#.into()).build(), "imports \"engine.open\""),
            (Raw::default().build()[..300].to_vec(), ""),
            (vec![0; 33 << 20], ""),
        ] {
            let error = supervisor.start("liar", module, Start::default()).err().unwrap();
            assert!(error.cause == Cause::Game && error.message.contains(words), "{words}: {error:?}");
        }
        let mut game = supervisor.start("infinite", raw(infinite).build(), Start::default()).unwrap();
        let error = game.tick(&Inbox::new()).unwrap_err();
        assert!(error.last.message.contains("[inf, 0.0, 0.0] is not finite"), "{error}");
    });
}

/// Case 11 for a real game, and criterion 5: the process is ended from outside.
#[test]
fn a_killed_game_continues_bit_for_bit() {
    let supervisor = Supervisor::new(setup("killed")).unwrap();
    let (module, start) = (sample("arena"), argument("units=500"));
    let mut game = supervisor.start("arena", module.clone(), start.clone()).unwrap();
    let inbox = |tick: u64| {
        let mut inbox = Inbox::new();
        let turn = tick as f32 * 0.05;
        inbox.input(Input {
            player: 9,
            buttons: buttons::FIRST * u32::from(tick % 11 < 5),
            axes: [turn.cos(), turn.sin(), 0.0, 0.0],
        });
        inbox
    };
    let mut alone = Plain::start(&module, &start);
    let digests: Vec<_> = (1..=850).map(|tick| alone.tick(&inbox(tick))).collect();

    let (mut kills, mut after_last_kill) = (Vec::new(), 0);
    while game.current_tick() < 850 {
        let next = game.current_tick() + 1;
        if [100, 175, 245].get(kills.len()) == Some(&next) {
            kill(game.process_id().unwrap());
            after_last_kill = 0;
        }
        match game.tick(&inbox(next)).unwrap() {
            Event::Ticked(t) => {
                assert_eq!(t.tick, next);
                after_last_kill += 1;
                assert!(game.look().unwrap().digest == digests[next as usize - 1], "different after tick {next}");
            }
            Event::Restarted { why, tick } => {
                assert_eq!(why.cause, Cause::Died);
                assert!(tick % 30 == 0 && next - tick <= 31, "back to {tick} from {next}");
                assert!(game.loading().compiled.is_none(), "the code is in the cache");
                kills.push(tick);
            }
        }
    }
    assert_eq!(kills, [90, 150, 240]);
    assert!(after_last_kill >= 600);
}

fn kill(process: u32) {
    let id = process.to_string();
    let done = if cfg!(windows) {
        Command::new("taskkill").args(["/F", "/PID", &id]).output()
    } else {
        Command::new("kill").args(["-9", &id]).output()
    };
    assert!(done.unwrap().status.success());
}

#[test]
fn a_running_game_gets_new_code() {
    let supervisor = Supervisor::new(setup("changed")).unwrap();
    let mut game = supervisor.start("village", sample("village"), argument("")).unwrap();
    (0..45).for_each(|_| drop(ticked(game.tick(&Inbox::new()))));
    let loading = game.change(sample("village_2")).unwrap();
    assert!(loading.notes.contains(&"Villager.mood: removed".to_owned()), "{:?}", loading.notes);
    assert_eq!(loading.log.lines[0].1, "20 people moved over in tick 45");
    let tables: BTreeMap<_, _> = game.look().unwrap().tables.into_iter().collect();
    assert_eq!((tables["Person"], tables["House"], tables["Tree"]), (20, 20, 1));
    assert_eq!(ticked(game.tick(&Inbox::new())).tick, 46);

    // From now on, a restart needs the new code and its own checkpoint.
    kill(game.process_id().unwrap());
    assert!(matches!(game.tick(&Inbox::new()), Ok(Event::Restarted { tick: 45, .. })));
    assert_eq!(ticked(game.tick(&Inbox::new())).tick, 46);

    // Broken code changes nothing.
    assert!(game.change(b"nonsense".to_vec()).is_err());
    assert_eq!(ticked(game.tick(&Inbox::new())).tick, 47);
}

/// The author makes a mistake, the game gives up, and the corrected version takes it from there.
#[test]
fn a_corrected_version_revives_a_game_that_was_given_up() {
    let mut setup = setup("revived");
    (setup.development, setup.give_up_after, setup.limits.call) = (true, 2, 100);
    setup.save_every = 5;
    let supervisor = Supervisor::new(setup).unwrap();
    let module = sample_as("faulty", Build::Development);
    let mut game = supervisor.start("faulty", module.clone(), argument("loop in tick 13")).unwrap();
    let gave_up = loop {
        if let Err(gave_up) = game.tick(&Inbox::new()) {
            break gave_up;
        }
    };
    // Development builds notice the loop themselves, and name the line.
    assert_eq!(gave_up.last.cause, Cause::Game);
    assert!(gave_up.last.message.contains("in faulty::endless"), "{gave_up}");

    let corrected = [module.as_slice(), &[0, 2, 1, b'x']].concat();
    game.change(corrected).unwrap();
    assert_eq!(ticked(game.tick(&Inbox::new())).tick, 11);
}

/// Case 12, and what the cache is for.
#[test]
fn compiled_code_is_kept_and_checked() {
    let supervisor = Supervisor::new(setup("cache")).unwrap();
    let start = || supervisor.start("counter", sample("counter"), Start::default()).unwrap();
    assert!(start().loading().compiled.is_some());
    assert!(start().loading().compiled.is_none());

    let file = std::fs::read_dir(folder("cache").join("code")).unwrap().next().unwrap().unwrap().path();
    let good = std::fs::read(&file).unwrap();
    let mut changed = good.clone();
    let middle = changed.len() / 2;
    changed[middle] ^= 0xff;
    for bad in [changed, b"nothing".to_vec(), Vec::new(), good[..good.len() - 1].to_vec()] {
        std::fs::write(&file, bad).unwrap();
        let mut game = start();
        assert_eq!(game.loading().not_usable.as_deref(), Some("the cached code is damaged"));
        assert!(game.loading().compiled.is_some());
        ticked(game.tick(&Inbox::new()));
        assert!(std::fs::read(&file).unwrap() == good, "replaced by good code");
    }

    // Code of another build of this program: same length, correct checksum.
    let at = good.windows(7).position(|w| w == b"\nengine").unwrap() + 8;
    let mut other = good.clone();
    other[at] = if other[at] == b'0' { b'1' } else { b'0' };
    let body: Vec<u8> = [&other[8..32], &other[64..]].concat();
    other[32..64].copy_from_slice(blake3::hash(&body).as_bytes());
    std::fs::write(&file, other).unwrap();
    assert_eq!(start().loading().not_usable.as_deref(), Some("the cached code was made for another engine"));
}

#[test]
fn a_game_can_end_itself() {
    let supervisor = Supervisor::new(setup("end")).unwrap();
    let mut raw = Raw::default();
    let end = [3u32, 8, 42, 0];
    raw.set_commands(end.iter().flat_map(|v| v.to_le_bytes()).collect());
    // Commands count from the start on, so this game ends before its first tick.
    let mut game = supervisor.start("ends", raw.build(), Start::default()).unwrap();
    assert_eq!(ticked(game.tick(&Inbox::new())).ended, Some(42));
    assert_eq!((game.process_id(), game.current_tick()), (None, 0));

    raw.start = format!("(i32.store (i32.const {}) (i32.const 0))", Raw::OUTBOX + 12);
    raw.tick = format!("(i32.store (i32.const {}) (i32.const 16))", Raw::OUTBOX + 12);
    let mut game = supervisor.start("ends", raw.build(), Start::default()).unwrap();
    let last = ticked(game.tick(&Inbox::new()));
    assert_eq!((last.tick, last.ended), (1, Some(42)));
    assert_eq!(ticked(game.tick(&Inbox::new())), last, "nothing happens after the end");
    assert!(game.process_id().is_none());
}

/// What a tool shows of a running game: pages of its tables, bit for bit, and the game does not notice.
#[test]
fn tables_can_be_read_page_by_page() {
    let supervisor = Supervisor::new(setup("rows")).unwrap();
    let (module, start) = (sample("arena"), argument("units=250"));
    let mut game = supervisor.start("arena", module.clone(), start.clone()).unwrap();
    let mut alone = Plain::start(&module, &start);
    let digest = (0..30).map(|_| (ticked(game.tick(&Inbox::new())), alone.tick(&Inbox::new())).1).last();

    let table = game.description().tables.iter().position(|t| t.name == "Unit").unwrap();
    let (mut ids, mut values) = (Vec::new(), Vec::new());
    for page in 0..4 {
        let rows = game.rows(table, page * Rows::MOST, u32::MAX).unwrap();
        assert_eq!((rows.tick, rows.all, rows.ids.len()), (30, 250, [100, 100, 50, 0][page as usize]));
        ids.extend(rows.ids);
        values.extend(rows.values);
    }
    alone.0.with_tables(|tables| {
        let all = tables.get("Unit").unwrap();
        assert!(all.ids().iter().map(|id| id.0).eq(ids));
        let wanted: Vec<u8> =
            (0..250).flat_map(|row| all.columns().flat_map(move |c| c.values.get(row).unwrap().to_vec())).collect();
        assert!(values == wanted, "other values than the game has");
    });
    assert!(game.rows(99, 0, 1).unwrap_err().message.contains("no table with this number"));
    assert_eq!(game.look().unwrap().digest, digest.unwrap());
    assert_eq!(ticked(game.tick(&Inbox::new())).tick, 31);
}

#[test]
fn a_game_with_cached_code_is_small() {
    let supervisor = Supervisor::new(setup("small")).unwrap();
    drop(supervisor.start("counter", sample("counter"), Start::default()).unwrap());
    let mut game = supervisor.start("counter", sample("counter"), Start::default()).unwrap();
    (0..100).for_each(|_| drop(ticked(game.tick(&Inbox::new()))));
    let memory = game.memory().unwrap();
    println!("counter: {:.1} MB resident, {:.1} MB private", memory.resident as f64 / 1e6, memory.private as f64 / 1e6);
    assert!(memory.resident < 20_000_000, "{memory:?}");
}
