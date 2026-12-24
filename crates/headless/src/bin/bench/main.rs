//! Measures the speed of fixed scenarios and prints the results as JSON. Started by `dev bench`,
//! which builds everything first and compares with the stored results.
//!
//! `bench <folder with sample modules> [words the names of scenarios must contain]`. The program
//! `game-host` must be next to this one.

mod bodies;

use headless::{measure::Results, native::NativeGame};
use runtime::*;
use std::{error::Error, path::Path, time::Instant};
use supervisor::{Event, Protect, Setup, Supervisor};

type Outcome<T = ()> = Result<T, Box<dyn Error>>;

fn main() -> Outcome {
    let mut args = std::env::args().skip(1);
    let folder = args.next().ok_or("usage: bench <folder with modules> [scenario]")?;
    let wanted = args.next().unwrap_or_default();
    let arena = std::fs::read(Path::new(&folder).join("arena.wasm"))?;
    let mut results = Results::default();
    for units in [5_000, 20_000] {
        if format!("tick arena {units}").contains(&wanted) {
            ticks(&arena, units, &mut results)?;
        }
    }
    if "code checkpoint".contains(&wanted) {
        code_and_checkpoint(&arena, &mut results)?;
    }
    if "process".contains(&wanted) {
        let counter = std::fs::read(Path::new(&folder).join("counter.wasm"))?;
        processes(&arena, &counter, &mut results)?;
    }
    if "bodies".contains(&wanted) {
        for _ in 0..3 {
            for (solids, threads) in [(1_000, 1), (100_000, 1), (100_000, 2), (100_000, 4), (100_000, 6)] {
                bodies::bodies(solids, threads, &mut results)?;
            }
        }
    }
    println!("{}", results.to_json());
    Ok(())
}

fn engine(mode: Mode) -> Outcome<Engine> {
    Ok(Engine::new(Settings { mode, build: "bench".into(), ..Settings::default() })?)
}
fn arena_start(units: u32) -> Start {
    Start { seed: 7, argument: format!("units={units}") }
}

/// Complete ticks: inbox, the game, and all checks. The variants take turns, so that a computer
/// that becomes slower meanwhile does not decide who wins.
fn ticks(arena: &[u8], units: u32, results: &mut Results) -> Outcome {
    const WARM_UP: usize = 100;
    const TICKS: usize = 300;
    let start = arena_start(units);
    let release = engine(Mode::Release)?.compile(arena)?;
    let development = engine(Mode::Development)?.compile(arena)?;
    let name = |variant: &str| format!("tick arena {units} {variant}");
    for _ in 0..5 {
        let mut native = NativeGame::<arena::Arena>::start(start.clone())?;
        let inbox = Inbox::new();
        results.round(&name("native"), WARM_UP, TICKS, || native.tick(&inbox))?;
        for (variant, code) in [("sandboxed", &release), ("development", &development)] {
            let mut game = Game::new(code)?;
            game.start(&start)?;
            results.round(&name(variant), WARM_UP, TICKS, || game.tick(&inbox))?;
            if game.digest() != native.digest() {
                return Err(format!("{}: the results differ, so the times mean nothing", name(variant)).into());
            }
            results.value(&format!("memory arena {units}"), "MB", game.memory_size() as f64 / 1e6);
        }
    }
    results.ratio(&format!("ratio arena {units} sandboxed to native"), &name("sandboxed"), &name("native"));
    results.ratio(&format!("ratio arena {units} development to native"), &name("development"), &name("native"));
    Ok(())
}

/// Compiling, loading from the cache, saving and restoring.
fn code_and_checkpoint(arena: &[u8], results: &mut Results) -> Outcome {
    let engine = engine(Mode::Release)?;
    let code = engine.compile(arena)?;
    let entry = code.to_entry()?;
    results.value("code arena module", "KB", arena.len() as f64 / 1e3);
    results.value("code arena cache entry", "KB", entry.len() as f64 / 1e3);
    for _ in 0..5 {
        results.round("code arena compile", 2, 10, || engine.compile(arena))?;
        results.round("code arena load from cache", 10, 50, || engine.load(code.hash(), &entry))?;
    }

    // A little more than the 6 MB that the target is about.
    let mut game = Game::new(&code)?;
    game.start(&arena_start(20_000))?;
    (0..100).try_for_each(|_| game.tick(&Inbox::new()))?;
    let mut saved = Checkpoint::default();
    results.value("checkpoint size", "MB", saved_size(&game, &mut saved)? as f64 / 1e6);
    for _ in 0..5 {
        results.round("checkpoint save", 10, 100, || game.checkpoint(&mut saved))?;
        // A complete restart after a crash, without the process: new memory, copy, checks.
        let mut times = Vec::new();
        for _ in 0..30 {
            let began = Instant::now();
            let mut again = Game::new(&code)?;
            again.restore(&saved)?;
            times.push(began.elapsed());
        }
        results.times("checkpoint restore", times);
        // The same with new code: tables are checked, copied into the inbox and taken over.
        let mut times = Vec::new();
        for _ in 0..30 {
            let began = Instant::now();
            Game::new(&code)?.reload(code.description(), &saved)?;
            times.push(began.elapsed());
        }
        results.times("checkpoint reload into changed code", times);
    }
    Ok(())
}

fn saved_size(game: &Game, to: &mut Checkpoint) -> Outcome<usize> {
    game.checkpoint(to)?;
    Ok(to.byte_len())
}

/// Games as players run them: in the sandbox, watched by a supervisor.
fn processes(arena: &[u8], counter: &[u8], results: &mut Results) -> Outcome {
    let here = std::env::current_exe()?;
    let folder = here.with_file_name("bench-run");
    let mut setup = Setup::new(here.with_file_name(format!("game-host{}", std::env::consts::EXE_SUFFIX)), &folder);
    setup.protect = if cfg!(windows) { Protect::FullyAndLeaveNothing } else { Protect::Not };
    let supervisor = Supervisor::new(setup)?;
    let start = |units: u32| supervisor::Start { seed: 7, argument: format!("units={units}"), ..Default::default() };

    let (mut compiling, mut cached) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        // An unknown section with a new content: the same game, but not in the cache.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos() as u64;
        let module = [arena, &[0, 13, 4], b"time", &now.to_le_bytes()].concat();
        for attempt in 0..4 {
            let began = Instant::now();
            let game = supervisor.start("arena", module.clone(), start(200))?;
            let times = if attempt == 0 { &mut compiling } else { &mut cached };
            times.push(began.elapsed());
            if game.loading().compiled.is_some() != (attempt == 0) {
                return Err("the cache did not work as this measurement expects".into());
            }
        }
    }
    results.times("process start, compiling", compiling);
    results.times("process start, cached", cached);

    let mut game = supervisor.start("arena", arena.to_vec(), start(5000))?;
    let mut outside = Vec::new();
    for _ in 0..400 {
        let began = Instant::now();
        if let Event::Ticked(t) = game.tick(&Inbox::new())? {
            // What the supervisor adds: two messages, and four changes of threads.
            outside.push(began.elapsed().saturating_sub(std::time::Duration::from_micros(t.micros.into())));
        }
    }
    results.times("process messages of a tick", outside);

    // A supervisor that ends a game and continues it, with a checkpoint of 20,000 units.
    let mut game = supervisor.start("arena", arena.to_vec(), start(20_000))?;
    let mut times = Vec::new();
    for _ in 0..10 {
        let began = Instant::now();
        game.change(arena.to_vec())?;
        times.push(began.elapsed());
    }
    results.times("process replaced with a checkpoint", times);

    drop(supervisor.start("counter", counter.to_vec(), Default::default())?); // now its code is in the cache
    let mut game = supervisor.start("counter", counter.to_vec(), Default::default())?;
    for _ in 0..100 {
        game.tick(&Inbox::new())?;
    }
    let memory = game.memory().ok_or("the game does not run")?;
    results.value("process counter resident", "MB", memory.resident as f64 / 1e6);
    results.value("process counter private", "MB", memory.private as f64 / 1e6);
    drop(game);
    // Windows may still hold the program for a moment. Then the next run cleans up.
    let _ = std::fs::remove_dir_all(&folder);
    Ok(())
}
