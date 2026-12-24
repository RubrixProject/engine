//! Criterion 9 of Phase 3: a million bodies, absurd sizes and speeds, invented row ids, and floods of questions,
//! sounds, effects and words harm only the game that sends them.

#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use ::gpu::Backend;
use player::Show;
use seat::{Opening, Recording, Screen};
use serde_json::{Map, Value};
use supervisor::{Cause, Failure, Inbox, Scenery, Start, Supervisor};
use test_games::sample;

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("storms").join(name)
}

fn show(test: &str, game: &str, start: Start, backend: Backend) -> Result<Show, Failure> {
    let opening = Opening::new("storms", backend.name(), Screen::Asked(160, 90));
    let mut setup = supervisor::Setup {
        programs: folder("programs"),
        ..player::setup(env!("CARGO_BIN_EXE_player"), folder(test), &opening)
    };
    setup.give_up_after = 1;
    let supervisor = Supervisor::new(setup).unwrap();
    Show::open(&supervisor, game, sample(game), start, &opening, Instant::now())
}

/// Plays the beginning of a course. Returns a number for all tables at the end, and the median time of a tick.
fn healthy(test: &str, backend: Backend, others: &AtomicBool) -> ([u8; 32], Duration) {
    let recording = Recording::from_text(test_games::COURSE).unwrap();
    let mut start = recording.start.clone();
    start.scenery.as_mut().unwrap().name = "floor".into();
    let mut game = show(test, "playground", start, backend).unwrap();
    let (mut inbox, mut times) = (Inbox::new(), Vec::new());
    let mut digest = None;
    for tick in 1.. {
        inbox.clear();
        recording.fill(tick, &mut inbox);
        let began = Instant::now();
        game.tick(&inbox).unwrap();
        times.push(began.elapsed());
        if tick % 50 == 0 {
            game.draw(0.5).unwrap();
        }
        if tick == 600 {
            digest = Some(game.running().look().unwrap().digest);
        }
        // Goes on for as long as somebody disturbs it.
        if tick >= 600 && !others.load(Relaxed) {
            break;
        }
    }
    times.sort();
    (digest.unwrap(), times[times.len() / 2])
}

/// Runs a storm for some ticks. It may fail, but then with a reason that somebody can understand.
fn storm(argument: &str, backend: Backend) -> Result<Map<String, Value>, Failure> {
    let floor = Scenery { name: "floor".into(), seed: 1, ..Scenery::default() };
    let start = Start { seed: 5, argument: argument.into(), scenery: Some(floor) };
    let began = Instant::now();
    let mut game = show(argument, "faulty", start, backend)?;
    let (started, mut slowest) = (began.elapsed(), Duration::ZERO);
    for _ in 0..8 {
        let began = Instant::now();
        game.tick(&Inbox::new())?;
        game.draw(0.5)?;
        slowest = slowest.max(began.elapsed());
    }
    let facts = game.facts(false)?;
    println!("{argument}: started after {started:?}, slowest tick with a picture {slowest:?}");
    println!("  {} {} {}", facts["game"], facts["sounds"], facts["particles"]);
    println!("  the card needs {} ms, memory {}", facts["gpu_ms"], facts["memory_mb"]);
    Ok(facts)
}

fn has_note(facts: &Map<String, Value>, words: &str) -> bool {
    facts["notes"].as_array().unwrap().iter().any(|note| note.as_str().unwrap().contains(words))
}

/// Lets the healthy game end, also after a mistake.
struct Over<'a>(&'a AtomicBool);
impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(false, Relaxed);
    }
}

fn storms_harm_nobody_else(bodies: u32, backend: Backend) {
    let (alone, _) = healthy(&format!("alone-{backend}"), backend, &AtomicBool::new(false));
    let storms = AtomicBool::new(true);
    std::thread::scope(|scope| {
        let over = Over(&storms);
        let beside = scope.spawn(|| healthy(&format!("beside-{backend}"), backend, &storms));

        let facts = storm(&format!("storm of bodies {bodies}"), backend).unwrap();
        assert!(facts["game"]["shown"].as_u64().unwrap() <= 1 << 17);
        assert!(has_note(&facts, "is not a size") && has_note(&facts, "outside of the world"), "{facts:?}");

        // As many as a list of commands may hold.
        let facts = storm("storm of wishes 25000", backend).unwrap();
        for words in ["there is no sound with the number", "there is no effect with the number", "too many words"] {
            assert!(has_note(&facts, words), "nobody says '{words}': {}", facts["notes"]);
        }
        let number = |a: &str, b: &str| facts[a][b].as_u64().unwrap();
        assert!((1..=64).contains(&number("sounds", "playing")) && number("sounds", "left_out") > 10_000);
        assert!((1..=100_000).contains(&number("particles", "drawn")));
        assert!(number("particles", "effects_left_out") > 10_000);

        let why = storm("storm of wishes 100000", backend).unwrap_err();
        assert!(why.cause == Cause::Game && why.message.contains("more than the limit"), "{why}");

        drop(over);
        let (digest, tick) = beside.join().unwrap();
        assert!(digest == alone, "a storm changed another game");
        println!("a tick of the game beside them: {tick:?}");
    });
}

#[test]
fn storms_harm_only_their_own_game() {
    storms_harm_nobody_else(100_000, Backend::Warp);
}

mod gpu {
    use super::*;

    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn a_million_bodies_harm_only_their_own_game() {
        storms_harm_nobody_else(1_000_000, Backend::Dx12);
    }
}
