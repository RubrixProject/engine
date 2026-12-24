//! A game that has taken over its process can say anything. The supervisor and other games survive it.
#![allow(clippy::unwrap_used)]

use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};
use supervisor::*;

fn setup(name: &str) -> Setup {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bad-host").join(name);
    let mut setup = Setup::new(env!("CARGO_BIN_EXE_bad-host"), &folder);
    setup.programs = folder.with_file_name("programs"); // one copy is enough for all
    setup.protect = if cfg!(windows) { Protect::FullyAndLeaveNothing } else { Protect::Not };
    setup.save_every = 2;
    setup.give_up_after = 3;
    setup
}
/// The smallest thing that has a description. The bad host never looks at it.
fn module() -> Vec<u8> {
    test_games::Raw::default().build()
}
fn plan(argument: &str) -> Start {
    Start { argument: argument.into(), ..Start::default() }
}

/// Only silence has to end soon. Windows sometimes needs a second for a crash when the computer is busy.
fn patience(cause: Cause) -> Duration {
    Duration::from_millis(if cause == Cause::Silent { 300 } else { 20_000 })
}

/// What each kind of misbehaviour is called in the end, and words that must be in the message.
const ALL: [(&str, Cause, &str); 11] = [
    ("exit", Cause::Died, "ended by itself, with code 3"),
    ("abort", Cause::Died, "ended by itself, with code"),
    ("silence", Cause::Silent, "did not answer within 300ms and was ended"),
    ("noise", Cause::Nonsense, "sent a message of unknown kind"),
    ("large", Cause::Nonsense, "with 4294967295 bytes, more than"),
    ("half", Cause::Silent, "did not answer within"),
    ("text", Cause::Nonsense, "sent a message of unknown kind"),
    ("early checkpoint", Cause::Nonsense, "sent \"Saved\" unasked"),
    ("wrong tick", Cause::Nonsense, "sent \"Ticked\" unasked"),
    ("wrong answer", Cause::Nonsense, "sent \"Compiled\" unasked"),
    ("flood", Cause::Nonsense, "sent \"Ticked\" unasked"),
];

#[test]
fn whatever_a_process_does_ends_as_an_error_of_that_game() {
    let good = Supervisor::new(setup("good")).unwrap();
    let mut healthy = good.start("healthy", module(), Start::default()).unwrap();
    let with_deadline = |tick| {
        let mut setup = setup("bad");
        setup.deadlines.tick = tick;
        Supervisor::new(setup).unwrap()
    };
    let (hurried, patient) = (with_deadline(patience(Cause::Silent)), with_deadline(patience(Cause::Died)));

    let done = &AtomicBool::new(false);
    std::thread::scope(|scope| {
        let watch = scope.spawn(move || {
            let mut longest = Duration::ZERO;
            while !done.load(Relaxed) {
                let began = Instant::now();
                assert!(matches!(healthy.tick(&Inbox::new()), Ok(Event::Ticked(_))));
                longest = longest.max(began.elapsed());
                std::thread::sleep(Duration::from_millis(2));
            }
            (healthy.current_tick(), longest)
        });
        let games = ALL.map(|(what, cause, words)| {
            let supervisor = if cause == Cause::Silent { hurried.clone() } else { patient.clone() };
            scope.spawn(move || {
                let mut game = supervisor.start(what, module(), plan(&format!("{what} at 5"))).unwrap();
                let mut restarts = 0;
                // Checkpoints exist for ticks 0, 2 and 4. The fifth tick fails every time.
                let gave_up = loop {
                    match game.tick(&Inbox::new()) {
                        Ok(Event::Ticked(t)) => assert!(t.tick < 5, "{what}"),
                        Ok(Event::Restarted { why, tick }) => {
                            assert!(why.cause == cause && why.message.contains(words), "{what}: {why:?}");
                            assert!(why.message.starts_with("tick 5: "), "{why}");
                            // The checkpoint of tick 4 is lost if it was still on its way.
                            assert!(tick == 4 || tick == 2, "{what}: {tick}");
                            restarts += 1;
                        }
                        Err(gave_up) => break gave_up,
                    }
                };
                assert_eq!((restarts, gave_up.failures, gave_up.last.cause), (2, 3, cause), "{what}: {gave_up}");
                assert_eq!(game.tick(&Inbox::new()), Err(gave_up), "it stays given up");
                assert!(game.process_id().is_none());
            })
        });
        let results = games.map(|game| game.join());
        done.store(true, Relaxed); // before anything can panic here, or the healthy game never stops
        let (ticks, longest) = watch.join().unwrap();
        results.into_iter().for_each(|r| r.unwrap());
        println!("the healthy game completed {ticks} ticks, the longest took {longest:?}");
        assert!(ticks > 100);
    });
}

/// A companion is not better than its game. Whatever happens to a question, the game goes on from its checkpoint.
#[test]
fn questions_go_wrong_in_the_same_ways() {
    let supervisor = Supervisor::new(setup("questions")).unwrap();
    std::thread::scope(|scope| {
        for (what, cause, words) in ALL {
            let supervisor = supervisor.clone();
            scope.spawn(move || {
                let mut game = supervisor.start(what, module(), Start::default()).unwrap();
                let limit = Duration::from_secs(20);
                for _ in 0..3 {
                    assert!(matches!(game.tick(&Inbox::new()), Ok(Event::Ticked(_))));
                }
                assert_eq!(game.ask(b"hello".to_vec(), limit), Ok(b"hello, too".to_vec()));
                let why = game.ask(what.into(), patience(cause)).unwrap_err();
                assert!(why.cause == cause && why.message.contains(words), "{what}: {why:?}");
                assert!(why.message.starts_with("asking: "), "{why}");
                match game.tick(&Inbox::new()) {
                    Ok(Event::Restarted { why: again, tick }) => assert!(again == why && tick == 2, "{what}: {tick}"),
                    other => panic!("{what}: {other:?}"),
                }
                assert_eq!(game.ask(b"hello".to_vec(), limit), Ok(b"hello, too".to_vec()));
            });
        }
    });
}

/// Whoever looks at a table gets no more than they asked for.
#[test]
fn too_many_rows_are_an_error_of_that_game() {
    let mut game = Supervisor::new(setup("rows")).unwrap().start("game", module(), Start::default()).unwrap();
    assert!(matches!(game.tick(&Inbox::new()), Ok(Event::Ticked(_))));
    let why = game.rows(0, 0, 5).unwrap_err();
    assert!(why.cause == Cause::Nonsense && why.message.contains("sent \"Rows\" unasked"), "{why:?}");
    assert!(matches!(game.tick(&Inbox::new()), Ok(Event::Restarted { .. })));
    assert!(matches!(game.tick(&Inbox::new()), Ok(Event::Ticked(_))));
}

/// The companion gets a process of its own before the first start. If that goes wrong, the game starts anyway.
#[test]
fn preparing_can_fail_without_harm() {
    let prepared = |what: &str, limit| {
        let mut setup = setup("preparing");
        (setup.prepare, setup.deadlines.prepare) = (Some(what.into()), limit);
        let mut game = Supervisor::new(setup).unwrap().start("game", module(), Start::default()).unwrap();
        assert!(matches!(game.tick(&Inbox::new()), Ok(Event::Ticked(_))), "{what}");
        game.loading().prepared.clone().unwrap()
    };
    std::thread::scope(|scope| {
        scope.spawn(|| assert!(prepared("hello", Duration::from_secs(20)).is_ok()));
        // It answers well, but never ends.
        scope.spawn(|| {
            let why = prepared("stay", Duration::from_millis(500)).unwrap_err();
            assert!(why.cause == Cause::Silent && why.message.contains("did not end within 500ms"), "{why:?}");
        });
        for (what, cause, words) in ALL {
            scope.spawn(move || {
                let why = prepared(what, patience(cause)).unwrap_err();
                assert!(why.cause == cause && why.message.contains(words), "{what}: {why:?}");
                assert!(why.message.starts_with("preparing: "), "{why}");
            });
        }
    });
}

#[test]
fn a_game_that_fails_at_the_start_is_not_tried_again() {
    let mut setup = setup("start");
    setup.deadlines.start = Duration::from_secs(1);
    let supervisor = Supervisor::new(setup).unwrap();
    for (what, cause) in [("exit", Cause::Died), ("silence", Cause::Silent), ("noise", Cause::Nonsense)] {
        let error = supervisor.start("game", module(), plan(&format!("{what} at start"))).err().unwrap();
        assert!(error.cause == cause && error.message.starts_with("start: "), "{error:?}");
    }
    let error = supervisor.start("game", b"no module".to_vec(), Start::default()).err().unwrap();
    assert_eq!(error.cause, Cause::Game);
}

#[test]
fn old_failures_are_forgotten_after_a_healthy_time() {
    let mut setup = setup("healthy");
    setup.healthy_after = 10;
    let supervisor = Supervisor::new(setup).unwrap();
    let mut game = supervisor.start("game", module(), Start::default()).unwrap();
    let mut restarts = 0;
    for tick in 0..150 {
        if tick % 20 == 19 {
            end(game.process_id().unwrap());
        }
        restarts += usize::from(matches!(game.tick(&Inbox::new()).unwrap(), Event::Restarted { .. }));
    }
    assert_eq!(restarts, 7, "more than three failures, but never three in a row");
}

/// As the task manager would do it.
fn end(process: u32) {
    let id = process.to_string();
    let mut command = if cfg!(windows) {
        let mut c = std::process::Command::new("taskkill");
        c.args(["/F", "/PID", &id]);
        c
    } else {
        let mut c = std::process::Command::new("kill");
        c.args(["-9", &id]);
        c
    };
    assert!(command.output().unwrap().status.success());
}
