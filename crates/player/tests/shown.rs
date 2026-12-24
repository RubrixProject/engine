//! Games as people will see them: played and drawn inside the sandbox. On WARP, which every computer with Windows has.

#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::Instant;

use ::gpu::Backend;
use game_host::{Companion, Physics, Step};
use player::{Inside, Show};
use scenes::Picture;
use seat::{Opening, Question, Screen};
use serde_json::{Map, Value};
use supervisor::{Inbox, Scenery, Start, Supervisor};
use test_games::sample;

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("shown").join(name)
}

fn opening() -> Opening {
    Opening::new("test", Backend::Warp.name(), Screen::Asked(160, 90))
}

fn start(argument: &str) -> Start {
    let floor = Scenery { name: "floor".into(), seed: 1, ..Scenery::default() };
    Start { seed: 7, argument: argument.into(), scenery: Some(floor) }
}

/// Starts a game that draws when it is asked.
fn show(test: &str, game: &str, start: Start, opening: &Opening) -> Show {
    // One copy of the program is enough for all.
    let setup = supervisor::Setup {
        programs: folder("programs"),
        ..player::setup(env!("CARGO_BIN_EXE_player"), folder(test), opening)
    };
    let supervisor = Supervisor::new(setup).unwrap();
    Show::open(&supervisor, game, sample(game), start, opening, Instant::now()).unwrap()
}

fn notes(facts: &Map<String, Value>) -> Vec<&str> {
    facts["notes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect()
}

/// How much of the picture has another colour than its first corner.
fn painted(picture: &Picture) -> f64 {
    let (pixels, _) = picture.pixels.as_chunks::<4>();
    pixels.iter().filter(|p| **p != pixels[0]).count() as f64 / pixels.len() as f64
}

#[test]
fn a_game_looks_the_same_inside_and_outside_of_the_sandbox() {
    let (opening, start) = (opening(), start("units=60"));
    let mut inside = show("same", "arena", start.clone(), &opening);

    let engine = runtime::Engine::new(runtime::Settings::default()).unwrap();
    let mut game = runtime::Game::new(&engine.compile(&sample("arena")).unwrap()).unwrap();
    let Start { seed, argument, scenery } = start;
    let mut outside = Inside::default();
    outside.open(scenery.as_ref(), &opening.to_bytes(), game_host::Preparing::over()).unwrap();
    game.start(&runtime::Start { seed, argument }).unwrap();
    // No row of this game has a body.
    let physics = Physics::new(Box::new(Vec::new), 1);
    game.with_tables(|t| outside.after(&Step { tables: t, physics: &physics, commands: &[] })).unwrap();

    let mut last = None;
    for blend in [0.5, 0.25, 1.0] {
        // More than one tick between two pictures.
        for _ in 0..20 {
            inside.tick(&Inbox::new()).unwrap();
            game.tick(&Inbox::new()).unwrap();
            game.with_tables(|t| outside.after(&Step { tables: t, physics: &physics, commands: &[] })).unwrap();
        }
        inside.draw(blend).unwrap();
        let picture = inside.picture().unwrap();
        outside.ask(&Question::Draw { blend, look: [0.0; 2] }.to_bytes()).unwrap();
        let wanted = outside.ask(&Question::Picture.to_bytes()).unwrap();
        assert!(picture.pixels == wanted, "the pictures at {blend} differ");
        assert!(last.replace(wanted) != Some(picture.pixels), "nobody moved");
    }
    let facts = inside.facts(false).unwrap();
    assert!(facts["game"]["shown"].as_u64().unwrap() >= 60, "{facts:?}");
    assert_eq!(notes(&facts), [""; 0]);
}

/// Somebody runs, jumps and finds coins. Sounds go nowhere here, but they take their time as with speakers.
#[test]
fn a_game_has_sounds_effects_and_words() {
    let recording = seat::Recording::from_text(test_games::COURSE).unwrap();
    let mut start = recording.start.clone();
    start.scenery.as_mut().unwrap().name = "floor".into();
    let mut game = show("heard", "playground", start, &opening());
    let (mut inbox, mut sounds, mut particles) = (Inbox::new(), 0, 0);
    let mut words = None;
    for tick in 1..=500 {
        inbox.clear();
        recording.fill(tick, &mut inbox);
        game.tick(&inbox).unwrap();
        if tick % 10 == 0 {
            game.draw(1.0).unwrap();
            let facts = game.facts(false).unwrap();
            assert_eq!(notes(&facts), [""; 0]);
            sounds = sounds.max(facts["sounds"]["playing"].as_u64().unwrap());
            particles = particles.max(facts["particles"]["drawn"].as_u64().unwrap());
            words = facts["game"]["letters"].as_u64();
        }
    }
    assert!(sounds >= 1, "nothing was heard");
    assert!(particles >= 32, "no coin glitters");
    // "4 of 14 coins" and "0:08.3" without spaces.
    assert_eq!(words, Some(16));
}

/// Criterion of Phase 2: a game with unknown looks or absurd sizes harms only its own picture.
#[test]
fn odd_games_harm_only_their_own_picture() {
    let opening = opening();
    let mut healthy = show("healthy", "arena", start("units=60"), &opening);
    healthy.tick(&Inbox::new()).unwrap();
    healthy.draw(1.0).unwrap();
    let before = healthy.picture().unwrap();

    for (test, text, rows) in [("odd", "odd things 1000", 1000), ("odd-million", "odd things 1000000", 1 << 17)] {
        let mut odd = show(test, "faulty", start(text), &opening);
        for _ in 0..5 {
            odd.tick(&Inbox::new()).unwrap();
            odd.draw(0.5).unwrap();
        }
        let facts = odd.facts(false).unwrap();
        let shown = facts["game"]["shown"].as_u64().unwrap();
        assert!(shown > 0 && shown < rows / 2, "{shown} rows are shown");
        let (picture, notes) = (odd.picture().unwrap(), notes(&facts));
        assert!(painted(&picture) > 0.1, "{text}: there is nothing in the picture");
        for part in ["no look with the number", "has no direction", "is not a size", "outside of the world"] {
            assert!(notes.iter().any(|n| n.contains(part)), "{text}: nobody says '{part}': {notes:#?}");
        }
        assert_eq!(notes.iter().any(|n| n.contains("only the first 131072 are shown")), rows > 1000, "{notes:#?}");
    }

    healthy.draw(1.0).unwrap();
    assert!(healthy.picture().unwrap().pixels == before.pixels, "somebody else changed this picture");
    healthy.tick(&Inbox::new()).unwrap();
}

/// An editor shows a game in a part of its window, and people drag that part larger and smaller.
#[test]
fn pictures_get_another_size() {
    let mut game = show("sizes", "arena", start("units=60"), &opening());
    game.tick(&Inbox::new()).unwrap();
    game.draw(1.0).unwrap();
    for size in [(231, 87), (64, 200)] {
        game.resize(size).unwrap();
        game.draw(1.0).unwrap();
        let picture = game.picture().unwrap();
        assert_eq!((picture.width, picture.height), size);
        assert!(painted(&picture) > 0.1, "{size:?}: there is nothing in the picture");
    }
    let why = game.resize((1 << 16, 1 << 16)).unwrap_err();
    assert!(why.message.contains("too large"), "{why:?}");
}

/// Without a limit, a thousand walls behind each other would keep the card busy until Windows takes it away.
#[test]
fn walls_that_fill_the_picture_are_left_out() {
    let opening = Opening { camera: Some([0.0, 5.0, 100.0, 0.0, 5.0, 0.0]), ..opening() };
    let mut walls = show("walls", "faulty", Start { scenery: None, ..start("huge things 1000") }, &opening);
    walls.tick(&Inbox::new()).unwrap();
    walls.draw(1.0).unwrap();
    let facts = walls.facts(false).unwrap();
    let objects = &facts["objects"];
    assert_eq!((objects["all"].as_u64(), objects["drawn"].as_u64()), (Some(1000), Some(256)), "{facts:?}");
    assert_eq!((objects["too_much"].as_u64(), facts["layers"].as_f64()), (Some(744), Some(1000.0)), "{facts:?}");
}

/// A game that has nothing to show gets the floor, and a hint why it is empty.
#[test]
fn a_game_that_cannot_be_seen_says_why() {
    let mut nothing = show("nothing", "counter", start(""), &opening());
    nothing.tick(&Inbox::new()).unwrap();
    nothing.draw(1.0).unwrap();
    let facts = nothing.facts(false).unwrap();
    let notes = notes(&facts);
    assert!(notes.len() == 1 && notes[0].contains("nothing to see"), "{notes:?}");
}

mod gpu {
    use super::*;

    #[test]
    #[ignore = "offscreen figure on the three backends"]
    fn animated_character_has_a_face_and_leaves_the_ground() {
        for backend in [Backend::Dx12, Backend::Vulkan, Backend::Warp] {
            let mut opening = Opening::new("avatar", backend.name(), Screen::Asked(240, 240));
            opening.camera = Some([0., 1.5, 1.9, 0., 1.25, 5.]);
            let mut game = show(&format!("avatar-{}", backend.name()), "playground", start(""), &opening);
            let mut frames = Vec::new();
            for tick in 1..=46 {
                let mut inbox = Inbox::new();
                inbox.input(supervisor::Input { player: 1, buttons: u32::from(tick == 16), ..Default::default() });
                game.tick(&inbox).unwrap();
                if tick == 15 || tick == 46 {
                    game.draw(1.).unwrap();
                    let picture = game.picture().unwrap();
                    let eyes: Vec<_> = picture
                        .pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .enumerate()
                        .filter(|(i, [r, g, b, _])| (95..145).contains(&(i % 240)) && *g > 185 && *b > 175 && *r < 155)
                        .map(|(i, _)| i / 240)
                        .collect();
                    frames.push(eyes);
                }
            }
            assert!(frames[0].len() > 10, "{backend:?}: no lit face");
            assert!(frames[1].len() < frames[0].len() / 2, "{backend:?}: no jump");
        }
    }

    /// The driver of a real card compiles shaders before the first start, in a process that is gone when the game runs.
    #[test]
    #[ignore = "needs a graphics card: dev test --suite gpu"]
    fn a_game_is_prepared_and_drawn_on_the_card() {
        for backend in [Backend::Dx12, Backend::Vulkan] {
            let name = backend.name();
            let mut game = show(
                &format!("card-{name}"),
                "arena",
                start("units=60"),
                &Opening { backend: name.into(), ..opening() },
            );
            let prepared = &game.running().loading().prepared;
            assert!(matches!(prepared, Some(Ok(_))), "{name}: {prepared:?}");
            game.tick(&Inbox::new()).unwrap();
            game.draw(1.0).unwrap();
            assert!(painted(&game.picture().unwrap()) > 0.1, "{name}: there is nothing in the picture");
            // Otherwise both processes compile at the same time, and the driver keeps the memory for it in this one.
            let waited = game.facts(false).unwrap()["start_ms"]["prepared"].as_f64().unwrap();
            assert!(waited > 100.0, "{name}: the card was opened after {waited} ms, before everything was prepared");
        }
    }
}
