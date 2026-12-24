//! A recorded game gives the same tables, bit for bit, however often it is played.

#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use ::gpu::Backend;
use seat::{Opening, Recording, Screen};
use supervisor::{Inbox, Setup, Supervisor};

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("again").join(name)
}

/// Plays a recording of `playground` with this number of threads, and draws a picture now and then if there is a
/// backend. Returns a number for all tables, ten times in the whole game.
fn play(recording: &Recording, run: usize, threads: u32, backend: Option<Backend>) -> Vec<[u8; 32]> {
    let opening = Opening::new("again", backend.unwrap_or(Backend::Warp).name(), Screen::Asked(160, 90));
    let mut setup = player::setup(env!("CARGO_BIN_EXE_player"), folder(&run.to_string()), &opening);
    if backend.is_none() {
        // A program that knows nothing about pictures, as on a server.
        setup = Setup::new(test_games::program("game-host"), folder(&run.to_string()));
        setup.protect = supervisor::Protect::FullyAndLeaveNothing;
    }
    setup.threads = threads;
    setup.programs = folder(if backend.is_none() { "programs" } else { "programs-with-pictures" });
    setup.deadlines.tick = Duration::from_secs(20);
    setup.deadlines.start = Duration::from_secs(60);
    let supervisor = Supervisor::new(setup).unwrap();
    let start = recording.start.clone();
    let mut game = supervisor.start("playground", test_games::sample("playground"), start).unwrap();
    let mut inbox = Inbox::new();
    let (mut seen, last) = (Vec::new(), recording.last_tick() + 60);
    for tick in 1..=last {
        inbox.clear();
        recording.fill(tick, &mut inbox);
        player::tick(&mut game, &inbox).unwrap();
        if backend.is_some() && tick % 200 == 0 {
            seat::draw(&mut game, tick as f32 / last as f32, [tick as f32, 0.2]).unwrap();
        }
        if tick % (last / 10) == 0 {
            seen.push(game.look().unwrap().digest);
        }
    }
    seen
}

fn is_the_same(recording: &Recording, times: usize, backend: Backend) {
    let next = AtomicUsize::new(0);
    let all = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..5 {
            scope.spawn(|| {
                loop {
                    let run = next.fetch_add(1, Relaxed);
                    if run >= times {
                        break;
                    }
                    let (threads, backend) = ([1, 12][run % 2], (run % 4 < 2).then_some(backend));
                    let began = Instant::now();
                    let seen = play(recording, run, threads, backend);
                    println!("run {run}: {threads} threads, {backend:?}, {:?}", began.elapsed());
                    all.lock().unwrap().push(seen);
                }
            });
        }
    });
    let all = all.into_inner().unwrap();
    assert!(all.len() == times && all[0].len() == 10);
    assert!(all[0].windows(2).all(|pair| pair[0] != pair[1]), "nothing happened");
    assert!(all.iter().all(|seen| *seen == all[0]), "{all:x?}");
}

/// Two runs with pictures and two without, each with one and with many threads.
#[test]
fn a_recorded_game_is_the_same_every_time() {
    let mut recording = Recording::from_text(test_games::COURSE).unwrap();
    // A processor needs too long to draw anything larger.
    recording.start.scenery.as_mut().unwrap().name = "floor".into();
    is_the_same(&recording, 4, Backend::Warp);
}

mod gpu {
    use super::*;

    /// Criterion 2 of Phase 3.
    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn a_recorded_game_is_the_same_ten_times() {
        is_the_same(&Recording::from_text(test_games::COURSE).unwrap(), 10, Backend::Dx12);
    }
}
