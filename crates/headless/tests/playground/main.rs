//! Somebody plays the sample `playground` from beginning to end, by recorded input.
#![allow(clippy::unwrap_used)]

mod walker;

use headless::native::NativeWorld;
use playground::Playground;
use runtime::{Inbox, Tables};
use sdk::prelude::*;
use seat::{PLAYER, Recording};

/// What somebody sees who watches.
#[derive(Clone, Copy, Debug)]
struct Seen {
    pos: Vec3,
    stands: bool,
    coins: u32,
    /// The tick in which the last coin was found, or 0.
    ended: u64,
}

fn column<T: bytemuck::Pod>(tables: &Tables<'_>, table: &str, column: &str) -> Vec<T> {
    tables.get(table).unwrap().column(column).unwrap().read().unwrap().collect()
}

fn see(tables: &Tables<'_>) -> Option<Seen> {
    let pos = column::<Vec3>(tables, "Person", "pos").first().copied()?;
    let stands = column::<u8>(tables, "Person", "stands")[0] != 0;
    Some(Seen { pos, stands, coins: column(tables, "Person", "coins")[0], ended: column(tables, "Round", "ended")[0] })
}

/// Criterion 8 of Phase 3: stairs, slopes, gaps, a narrow door and moving floors.
#[test]
fn somebody_walks_through_the_whole_course() {
    let recording = Recording::from_text(test_games::COURSE).unwrap();
    let mut world = NativeWorld::<Playground>::start(&recording.start, 2).unwrap();
    let (mut inbox, mut highest, mut last) = (Inbox::new(), 0.0f32, None);
    // The order in which somebody comes by, with the height of the feet.
    let mut places = vec![
        ("the stairs", vec3(0.0, 1.0, -8.0)),
        ("behind the first gap", vec3(0.0, 2.0, -17.5)),
        ("behind the second gap", vec3(0.0, 2.0, -23.5)),
        ("the slope", vec3(0.0, 3.0, -29.0)),
        ("the room", vec3(0.0, 4.0, -36.0)),
        ("behind the door", vec3(4.8, 4.0, -36.0)),
        ("the moving floor", vec3(12.5, 4.0, -36.0)),
        ("behind the moving floor", vec3(20.5, 4.0, -36.0)),
        ("the lift", vec3(24.7, 7.0, -36.0)),
        ("the tower", vec3(28.7, 10.0, -36.0)),
        ("the end of the slide", vec3(28.7, 0.0, -24.0)),
    ];
    places.reverse();
    for tick in 1..=recording.last_tick() + 60 {
        inbox.clear();
        recording.fill(tick, &mut inbox);
        world.tick(&inbox).unwrap();
        let seen = world.look(see).unwrap();
        assert!(seen.pos.y > -0.05, "tick {tick}: fell through the ground at {}", seen.pos);
        highest = highest.max(seen.pos.y);
        if places.last().is_some_and(|(_, at)| at.distance(seen.pos) < 1.0) {
            places.pop();
        }
        last = Some(seen);
    }
    let last = last.unwrap();
    println!("{last:?}, highest {highest}");
    assert_eq!(places, [], "never got there");
    assert!(last.coins == 14 && last.ended > 0, "{last:?}");
    assert!((highest - 10.0).abs() < 2.0, "{highest} m");
}

/// Plays again and writes down what it did. Necessary after every change of the course:
/// `cargo test --workspace --test playground -- --ignored write_down`
#[test]
#[ignore = "writes a file of this repository"]
fn write_down_a_walk_through_the_course() {
    let scenery = supervisor::Scenery { name: "valley".into(), count: 20_000, seed: 1, open: 45.0 };
    let start = supervisor::Start { seed: 1, argument: String::new(), scenery: Some(scenery) };
    let mut world = NativeWorld::<Playground>::start(&start, 2).unwrap();
    let mut recording = Recording::new(start);
    let mut walker = walker::Walker::new();
    let mut inbox = Inbox::new();
    for tick in 1.. {
        let input = world.look(|tables| walker.decide(see(tables), &column::<Vec3>(tables, "Transport", "pos")));
        let Some(input) = input else { break };
        assert!(tick < 60 * 180, "stuck: {:?} at {:?}", walker.plan(), world.look(see));
        recording.add(tick, supervisor::Input { player: PLAYER, ..input });
        inbox.clear();
        recording.fill(tick, &mut inbox);
        world.tick(&inbox).unwrap();
    }
    std::fs::write(test_games::COURSE_FILE, recording.to_text()).unwrap();
    println!("{} ticks, {:?}", recording.last_tick(), world.look(see));
}
