//! Characters stand, walk, climb, jump and ride, as a player expects it.

#![allow(clippy::unwrap_used)]

mod lab;

use lab::{Lab, Run, Seen, Thing, block, free, near, person, run};
use sdk::prelude::*;

/// Row 0 is a person at `pos` who always walks in the direction `walk`. The rest is `around`.
fn walker(pos: Vec3, walk: Vec3, around: Vec<Thing>) -> Run {
    let mut around = Some(around);
    run(move |lab: &mut Lab, _| {
        if let Some(around) = around.take() {
            lab.things.insert(Thing { walk, ..person(pos) });
            around.into_iter().for_each(|thing| {
                lab.things.insert(thing);
            });
        }
    })
}

fn rests(pos: Vec3, size: Vec3) -> Thing {
    Thing { pos, size, ..block() }
}

/// All places on the way. A game has 30 ticks per second here, if it does not say anything else.
fn way(run: &mut Run, ticks: u32) -> Vec<Seen> {
    (0..ticks).map(|_| run.ticks(1).thing(0)).collect()
}

#[test]
fn it_stands_still_and_walks_as_fast_as_it_is_told() {
    let mut run = walker(Vec3::ZERO, Vec3::ZERO, vec![]);
    let seen = run.ticks(60).thing(0);
    near(seen.pos, Vec3::ZERO, 0.002);
    assert!(seen.ground);

    let mut run = walker(Vec3::ZERO, vec3(5.0, 0.0, 0.0), vec![]);
    let all = way(&mut run, 45);
    // Full speed after 0.1 seconds.
    near(all[4].velocity, vec3(5.0, 0.0, 0.0), 0.01);
    near(all[44].pos - all[14].pos, vec3(5.0, 0.0, 0.0), 0.02);
    assert!(all.iter().all(|s| s.ground && s.pos.y.abs() < 0.01 && s.up() == 1.0));
}

#[test]
fn it_falls_and_lands() {
    let mut run = walker(vec3(0.0, 5.0, 0.0), Vec3::ZERO, vec![]);
    let all = way(&mut run, 45);
    // Five metres take one second.
    let landed = all.iter().position(|s| s.ground).unwrap();
    assert!((28..=32).contains(&landed), "{landed}");
    assert!(all.iter().all(|s| s.pos.y > -0.05), "it does not sink in");
    near(all[44].pos, Vec3::ZERO, 0.01);
    assert_eq!(all[44].velocity.y, 0.0);
}

#[test]
fn a_jump_is_as_high_as_its_speed() {
    let mut run = run(|lab: &mut Lab, world| {
        if world.tick() == 0 {
            lab.things.insert(Thing { walk: vec3(4.0, 0.0, 0.0), ..person(Vec3::ZERO) });
        }
        if world.tick() == 30 {
            lab.things.columns_mut().velocity[0].y = 6.0;
        }
    });
    let all = way(&mut run, 80);
    let top = all.iter().map(|s| s.pos.y).fold(0.0, f32::max);
    // v² / 2g is 1.83.
    assert!((1.7..1.95).contains(&top), "{top}");
    let air = all.iter().filter(|s| !s.ground).count();
    assert!((34..=39).contains(&air), "{air} ticks in the air");
    assert!(all[79].ground && all[79].pos.y.abs() < 0.01);
}

#[test]
fn it_climbs_stairs_up_and_down_without_leaving_the_ground() {
    // Twelve steps of 0.25 up, a landing, and twelve down.
    let step = |n: usize, side: f32| {
        let high = 0.25 * (n + 1) as f32;
        rests(vec3(side * (6.0 + (11 - n) as f32 * 0.35), high / 2.0, 0.0), vec3(0.35, high, 4.0))
    };
    let mut around: Vec<Thing> = (0..12).flat_map(|n| [step(n, -1.0), step(n, 1.0)]).collect();
    around.push(rests(vec3(0.0, 1.5, 0.0), vec3(11.65, 3.0, 4.0)));
    let mut run = walker(vec3(-12.0, 0.0, 0.0), vec3(5.0, 0.0, 0.0), around);
    let all = way(&mut run, 160);
    let top = all.iter().map(|s| s.pos.y).fold(0.0, f32::max);
    assert!((2.98..3.05).contains(&top), "{top}");
    let last = all[159].pos;
    assert!(last.x > 11.0 && last.y.abs() < 0.02, "{last}");
    assert!(all.iter().all(|s| s.ground), "always on the ground");
    // Smoothly: never more than a hand in one tick.
    let jolt = all.windows(2).map(|w| (w[1].pos.y - w[0].pos.y).abs()).fold(0.0, f32::max);
    assert!(jolt < 0.2, "{jolt}");
}

#[test]
fn what_is_higher_than_a_stair_stops_it() {
    for (high, over) in [(0.3, true), (0.6, false)] {
        let around = vec![rests(vec3(4.0, high / 2.0, 0.0), vec3(4.0, high, 4.0))];
        let mut run = walker(Vec3::ZERO, vec3(5.0, 0.0, 0.0), around);
        let last = run.ticks(60).thing(0).pos;
        assert_eq!(last.x > 3.0, over, "{high} high: {last}");
    }
}

#[test]
fn slopes_up_to_45_degrees_are_walked_and_steeper_ones_are_not() {
    for (degrees, over) in [(20.0_f32, true), (43.0, true), (60.0, false)] {
        let turn = Quat::from_rotation_z(degrees.to_radians());
        // The upper side goes through the origin.
        let slope = Thing { turn, ..rests(turn * vec3(10.0, -0.5, 0.0), vec3(20.0, 1.0, 6.0)) };
        let mut run = walker(vec3(-3.0, 0.0, 0.0), vec3(4.0, 0.0, 0.0), vec![slope]);
        let all = way(&mut run, 75);
        let last = all[74].pos;
        if over {
            near(last, vec3(last.x, last.x * degrees.to_radians().tan(), 0.0), 0.08);
            assert!(last.x > 6.0, "{degrees} degrees: {last}");
            assert!(all.iter().all(|s| s.ground), "{degrees} degrees");
        } else {
            assert!(last.y < 0.7, "{degrees} degrees: {last}");
        }
    }
}

#[test]
fn it_stays_where_it_is_on_a_slope() {
    let turn = Quat::from_rotation_z(30.0_f32.to_radians());
    let slope = Thing { turn, ..rests(turn * vec3(10.0, -0.5, 0.0), vec3(20.0, 1.0, 6.0)) };
    let mut run = walker(vec3(6.0, 3.6, 0.0), Vec3::ZERO, vec![slope]);
    let early = run.ticks(60).thing(0).pos;
    let late = run.ticks(300).thing(0).pos;
    near(late, early, 0.02);
}

#[test]
fn it_walks_over_small_gaps_and_falls_into_large_ones() {
    for (gap, over) in [(0.25, true), (1.5, false)] {
        let around = [-1.0, 1.0].map(|side| rests(vec3(side * (5.0 + gap / 2.0), 2.0, 0.0), vec3(10.0, 4.0, 4.0)));
        let mut run = walker(vec3(-3.0, 4.0, 0.0), vec3(3.0, 0.0, 0.0), around.to_vec());
        let last = run.ticks(80).thing(0).pos;
        assert_eq!(last.y > 3.9, over, "a gap of {gap}: {last}");
    }
}

#[test]
fn walls_stop_it_at_any_speed() {
    for speed in [3.0, 50.0] {
        // A thin wall across the way, and one at a slant.
        let turn = Quat::from_rotation_y(0.5);
        for (turn, slides) in [(Quat::IDENTITY, false), (turn, true)] {
            let wall = Thing { turn, ..rests(vec3(4.0, 1.5, 0.0), vec3(0.1, 3.0, 400.0)) };
            let mut run = walker(Vec3::ZERO, vec3(speed, 0.0, 0.0), vec![wall]);
            let last = run.ticks(60).thing(0).pos;
            let before = (turn.inverse() * (last - vec3(4.0, 0.0, 0.0))).x;
            assert!((-0.6..=-0.3).contains(&before), "{speed} m/s: {before} at {last}");
            assert_eq!(last.z.abs() > 1.0, slides, "{speed} m/s: {last}");
            assert!(last.y.abs() < 0.05, "{last}");
        }
    }
}

#[test]
fn it_does_not_fit_under_a_low_roof() {
    for (high, fits) in [(2.2, true), (1.4, false)] {
        let around = vec![rests(vec3(4.0, high + 0.5, 0.0), vec3(3.0, 1.0, 4.0))];
        let mut run = walker(Vec3::ZERO, vec3(4.0, 0.0, 0.0), around);
        let last = run.ticks(90).thing(0).pos;
        assert_eq!(last.x > 6.0, fits, "{high} high: {last}");
        assert!(last.y.abs() < 0.05, "{last}");
    }
}

#[test]
fn it_rides_on_what_moves() {
    // A floor that goes in circles, up and down, and turns.
    let mut run = run(|lab: &mut Lab, world| {
        let at = |time: f32| vec3((time * 0.8).sin() * 6.0, 2.0 + (time * 1.1).sin(), (time * 0.8).cos() * 6.0);
        let time = world.tick() as f32 / 30.0;
        if world.tick() == 0 {
            lab.things.insert(person(at(0.0) + Vec3::Y * 0.25));
            lab.things.insert(Thing { body: Body::MOVED, ..rests(at(0.0), vec3(4.0, 0.5, 4.0)) });
        }
        lab.things.columns_mut().pos[1] = at(time);
    });
    for tick in 0..300 {
        run.tick();
        let (rider, floor) = (run.thing(0), run.thing(1));
        assert!(rider.ground, "tick {tick}: {rider:?} on {floor:?}");
        let off = rider.pos - floor.pos - Vec3::Y * 0.25;
        assert!(off.length() < 0.35, "tick {tick}: {off} away from where it stood");
    }
}

#[test]
fn a_door_pushes_it_away() {
    let mut run = run(|lab: &mut Lab, world| {
        let tick = world.tick() as f32;
        if tick == 0.0 {
            lab.things.insert(person(Vec3::ZERO));
            lab.things.insert(Thing { body: Body::MOVED, ..rests(vec3(-3.0, 1.5, 0.0), vec3(0.3, 3.0, 4.0)) });
        }
        lab.things.columns_mut().pos[1].x = -3.0 + tick * 0.05;
    });
    let last = run.ticks(100).thing(0).pos;
    // The door is at 2 now.
    assert!((2.4..3.2).contains(&last.x) && last.y.abs() < 0.05, "{last}");
}

#[test]
fn it_pushes_what_is_light_and_not_what_is_heavy() {
    let mut moved = [50.0, 5000.0].map(|mass| {
        let crate_ = Thing { mass, ..free(vec3(2.0, 0.5, 0.0)) };
        let mut run = walker(Vec3::ZERO, vec3(3.0, 0.0, 0.0), vec![crate_]);
        run.ticks(60).thing(1).pos.x - 2.0
    });
    moved.iter_mut().for_each(|m| *m = (*m * 100.0).round() / 100.0);
    assert!(moved[0] > 1.0, "50 kg moved by {}", moved[0]);
    assert!(moved[1] < 0.3, "five tonnes moved by {}", moved[1]);
}

#[test]
fn a_crowd_does_not_melt_into_one() {
    let mut run = run(|lab: &mut Lab, world| {
        if world.tick() == 0 {
            for n in 0..64 {
                lab.things.insert(person(vec3((n % 8) as f32 * 2.0 - 7.0, 0.0, (n / 8) as f32 * 2.0 - 7.0)));
            }
        }
        let things = lab.things.columns_mut();
        for (walk, pos) in things.walk.iter_mut().zip(things.pos.iter()) {
            *walk = (-*pos).clamp_length_max(4.0);
        }
    });
    run.ticks(300);
    let all: Vec<Vec3> = (0..64).map(|n| run.thing(n).pos).collect();
    let mut closest = f32::MAX;
    for (n, a) in all.iter().enumerate() {
        assert!(a.y.abs() < 0.1, "nobody is squeezed out: {a}");
        for b in &all[..n] {
            closest = closest.min(a.distance(*b));
        }
    }
    let wide = 2.0 * all.iter().map(|p| p.length()).fold(0.0, f32::max);
    assert!(closest > 0.5, "two are {closest} apart");
    assert!(wide < 12.0, "they did come together: {wide}");
}
