//! A crowd among boxes, in a valley full of solid things.

use std::time::Instant;

use headless::{measure::Results, native::NativeGame};
use physics::Physics;
use runtime::{Inbox, Start};
use scenery::Wish;
use sdk::prelude::*;

/// Characters that walk in circles.
const PEOPLE: usize = 100;
/// Boxes that are thrown up as soon as they come to rest.
const RESTLESS: usize = 300;
/// Boxes that sleep in piles of five.
const PILED: usize = 600;

#[table]
struct Thing {
    #[field(position)]
    pos: Vec3,
    #[field(rotation)]
    turn: Quat,
    #[field(look)]
    look: Asset,
    #[field(body)]
    body: Body,
    #[field(velocity)]
    velocity: Vec3,
    #[field(walk)]
    walk: Vec3,
    #[field(ground)]
    ground: bool,
}

#[game]
pub struct Crowd {
    things: Table<Thing>,
}

/// Number `n` of a square with places `apart` metres from each other.
fn place(n: usize, side: usize, apart: f32) -> Vec3 {
    let at = |n: usize| (n as f32 - side as f32 / 2.0) * apart;
    vec3(at(n % side), 0.0, at(n / side))
}

impl Game for Crowd {
    fn start(&mut self, _: &mut World) {
        let thing = |pos, body, look| Thing { pos, body, look, ..Thing::default() };
        for n in 0..PEOPLE {
            self.things.insert(thing(place(n, 10, 4.0) + vec3(1.0, 0.0, 1.0), Body::CHARACTER, Asset::FIGURE));
        }
        for n in 0..RESTLESS {
            let look = [Asset::BLOCK, Asset::BALL, Asset::CYLINDER][n % 3];
            self.things.insert(thing(place(n, 18, 2.2) + vec3(0.0, 3.0, 0.0), Body::FREE, look));
        }
        for n in 0..PILED {
            let high = vec3(30.0, (n % 5) as f32 + 0.5, 0.0);
            self.things.insert(thing(place(n / 5, 12, 2.0) + high, Body::FREE, Asset::BLOCK));
        }
    }

    fn tick(&mut self, world: &mut World) {
        let time = world.time() as f32;
        let things = self.things.columns_mut();
        for (n, walk) in things.walk[..PEOPLE].iter_mut().enumerate() {
            let (z, x) = (time * 0.7 + n as f32).sin_cos();
            *walk = vec3(x, 0.0, z) * 5.0;
        }
        for n in PEOPLE..PEOPLE + RESTLESS {
            if things.velocity[n].length_squared() < 0.04 {
                // Back to the middle.
                let side = -things.pos[n] * 0.1;
                things.velocity[n] = vec3(side.x, 5.0, side.z);
            }
        }
    }
}

/// How long the bodies of a tick take, and what the scenery needs.
pub fn bodies(solids: usize, threads: usize, results: &mut Results) -> crate::Outcome {
    const WARM_UP: usize = 60;
    const TICKS: usize = 200;
    let name = format!("bodies among {solids} solids, {threads} threads");
    let mut game = NativeGame::<Crowd>::start(Start::default())?;
    let scenery = move || scenery::solids("valley", &Wish { count: solids, seed: 1, open: 60.0 });
    let mut physics = Physics::new(Box::new(scenery), threads);
    let (mut times, mut awake) = (Vec::new(), 0);
    for tick in 0..=WARM_UP + TICKS {
        if tick > 0 {
            let inbox: Inbox = physics.inbox().clone();
            game.tick(&inbox)?;
        }
        let before = sandbox::Memory::of_this_program()?.private;
        let began = Instant::now();
        game.with_tables(|t| physics.advance(t, tick as u64, game.commands().accepted()))?;
        let took = began.elapsed();
        if tick == 0 {
            let more = sandbox::Memory::of_this_program()?.private as f64 - before as f64;
            results.value(&format!("solids {solids} memory"), "MB", more / 1e6);
            results.value(&format!("solids {solids} first tick"), "ms", took.as_secs_f64() * 1e3);
        } else if tick > WARM_UP {
            times.push(took);
            awake += physics.facts().awake;
        }
    }
    let facts = physics.facts();
    if facts.bodies != PEOPLE + RESTLESS + PILED {
        return Err(format!("there are only {} bodies", facts.bodies).into());
    }
    results.value(&format!("{name}, awake"), "", awake as f64 / TICKS as f64);
    results.times(&name, times);
    Ok(())
}
