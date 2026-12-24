//! The same game always gives the same bodies, bit for bit: again and again, and on any number of threads.

#![allow(clippy::unwrap_used)]

mod lab;

use lab::{Thing, block, free, person, run_in};
use sdk::prelude::*;

/// Everything at once: piles that fall over, a crowd that walks through them, lifts, zones, questions, and rows that
/// come and go.
fn turmoil(lab: &mut Lab, world: &mut World) {
    let tick = world.tick();
    if tick == 0 {
        for n in 0..300 {
            let pos = vec3((n % 10) as f32 * 1.02 - 5.0, 0.6 + (n / 100) as f32 * 1.1, (n / 10 % 10) as f32 * 1.03);
            let look = [Asset::BLOCK, Asset::BALL, Asset::CYLINDER, Asset::WEDGE, Asset::CONE][n % 5];
            lab.things.insert(Thing { look, touch: n % 7 == 0, ..free(pos) });
        }
        for n in 0..40 {
            lab.things.insert(person(vec3(-9.0 - (n % 4) as f32, 0.0, n as f32 * 0.25)));
        }
        let lift = Thing { body: Body::MOVED, size: vec3(4.0, 0.3, 4.0), pos: vec3(6.0, 0.2, 5.0), ..block() };
        lab.things.insert(lift);
    }
    let things = lab.things.columns_mut();
    for row in 0..things.body.len() {
        if things.body[row] == Body::CHARACTER {
            things.walk[row] = vec3(4.0, 0.0, (row as f32).sin());
            if (tick as usize + row).is_multiple_of(40) {
                things.velocity[row].y = 5.0;
            }
        } else if things.body[row] == Body::MOVED {
            things.pos[row].y = 0.2 + 2.0 * (world.time() as f32).sin().abs();
        }
    }
    // The answers count, too.
    let hits: f32 = world.hits().iter().map(|h| h.distance).sum();
    for n in 0..20 {
        world.cast(Cast::ball(0.3, vec3(-12.0, 0.5 + hits * 1e-3, n as f32 * 0.5), Vec3::X * 30.0).number(n));
    }
    if tick % 5 == 4 {
        let gone = world.random().below(lab.things.len() as u32 - 50) as usize;
        lab.things.remove_row(gone);
        let pos = vec3(world.random().range(-4.0..4.0), 6.0 + world.touches().len() as f32 * 0.1, 5.0);
        lab.things.insert(free(pos));
    }
}

use lab::Lab;

fn digests(threads: usize) -> Vec<[u8; 32]> {
    let scenery = || scenery::solids("town", &scenery::Wish { count: 3000, seed: 1, open: 0.0 });
    let mut run = run_in(scenery, threads, turmoil);
    let all = (0..200).map(|_| {
        run.tick();
        run.digest()
    });
    let all = all.collect();
    assert!(run.facts().awake > 100, "{:?}", run.facts());
    all
}

#[test]
fn the_same_ten_times_with_one_and_twelve_threads() {
    let first = digests(1);
    std::thread::scope(|scope| {
        for threads in [1, 12, 1, 12, 5, 12, 1, 12, 2] {
            let first = &first;
            scope.spawn(move || {
                let again = digests(threads);
                let differs = first.iter().zip(&again).position(|(a, b)| a != b);
                assert_eq!(differs, None, "the first tick that differs, with {threads} threads");
            });
        }
    });
}
