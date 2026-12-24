//! The player program with a window outside of every monitor. It never takes the focus, and hears nobody.

#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ::gpu::Backend;
use seat::{Now, Opening, Screen};
use supervisor::{Event, Inbox, Running, Scenery, Start, Supervisor};
use test_games::sample;

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("windows").join(name)
}

fn start(test: &str, backend: Backend) -> Running {
    let opening = Opening::new("A window for tests", backend.name(), Screen::Away(320, 180));
    let setup = supervisor::Setup {
        programs: folder("programs"),
        ..player::setup(env!("CARGO_BIN_EXE_player"), folder(test), &opening)
    };
    let floor = Scenery { name: "floor".into(), seed: 1, ..Scenery::default() };
    let start = Start { seed: 7, argument: "units=60".into(), scenery: Some(floor) };
    Supervisor::new(setup).unwrap().start("arena", sample("arena"), start).unwrap()
}

/// A tick with what the player wants, if there is one.
fn tick(game: &mut Running) -> Now {
    let now = seat::now(game).unwrap();
    let mut inbox = Inbox::new();
    inbox.input(now.input());
    let ticked = game.tick(&inbox).unwrap();
    assert!(matches!(ticked, Event::Ticked(_)), "{ticked:?}");
    now
}

/// Goes on until so many pictures were shown, and returns what the window says then.
fn play(game: &mut Running, pictures: u64) -> (Now, serde_json::Map<String, serde_json::Value>) {
    let began = Instant::now();
    loop {
        assert!(began.elapsed() < Duration::from_secs(60), "there are no pictures");
        let now = tick(game);
        assert!(!now.focus, "a window for tests has the focus");
        std::thread::sleep(Duration::from_millis(10));
        let facts = seat::facts(game, false).unwrap();
        if facts["frames"].as_u64().unwrap() >= pictures {
            return (now, facts);
        }
    }
}

fn a_game_has_a_window(test: &str, backend: Backend) {
    let mut game = start(test, backend);
    let (now, facts) = play(&mut game, 5);
    assert_eq!((now.size, now.focus, now.mouse, now.closing), ((320, 180), false, false, false));
    assert_eq!((now.buttons, now.axes), (0, [0.0; 4]));
    assert!(now.place.unwrap().x < -10_000);
    assert_eq!(facts["window"]["size"], serde_json::json!([320, 180]));
    assert_eq!(facts["notes"], serde_json::json!([]));
    let first = seat::picture(&mut game, (320, 180)).unwrap();
    assert!(first.iter().any(|v| *v != first[0]), "the window is empty");

    // Criterion 7 of Phase 3: turning the view needs no tick. Everything else stands still by now.
    std::thread::sleep(Duration::from_millis(200));
    let mut next = || seat::picture(&mut game, (320, 180)).unwrap();
    assert!(next() == next(), "something moves without a tick");
    let before = next();
    seat::look(&mut game, [1.0, 0.0]).unwrap();
    assert!(seat::picture(&mut game, (320, 180)).unwrap() != before, "the view did not turn");

    // A key that goes down is in a picture some time later.
    seat::press(&mut game, seat::FORWARD).unwrap();
    let (now, facts) = play(&mut game, 5);
    assert!(now.axes[..2] == [0.0, 1.0] && facts["key_ms"]["median"].as_f64().is_some_and(|ms| ms > 0.0), "{facts:?}");
    seat::press(&mut game, 0).unwrap();

    // The window goes with its process, and the game goes on in another one, with another window.
    let (old, tick) = (game.process_id().unwrap(), game.current_tick());
    let mut kill = std::process::Command::new("taskkill");
    assert!(kill.args(["/F", "/PID", &old.to_string()]).output().unwrap().status.success());
    let restarted = game.tick(&Inbox::new()).unwrap();
    assert!(matches!(restarted, Event::Restarted { .. }), "{restarted:?}");
    assert!(game.current_tick() <= tick && game.process_id() != Some(old));
    play(&mut game, 3);
}

#[test]
fn a_game_has_a_window_on_warp() {
    a_game_has_a_window("warp", Backend::Warp);
}

mod gpu {
    use super::*;

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn a_game_has_a_window_on_the_card() {
        for backend in [Backend::Dx12, Backend::Vulkan] {
            a_game_has_a_window(backend.name(), backend);
        }
    }
}
