//! What rows with bodies do, seen from a game.

#![allow(clippy::unwrap_used)]

mod lab;

use std::cell::RefCell;
use std::rc::Rc;

use lab::{Plain, Thing, Upright, block, free, near, person, run, run_in};
use physics::{MAX_BODIES, MAX_FREE, Solid};
use sdk::prelude::*;

/// Something that a script writes down for its test.
fn paper<T: Default + 'static>() -> (Rc<RefCell<T>>, Rc<RefCell<T>>) {
    let paper = Rc::new(RefCell::new(T::default()));
    (paper.clone(), paper)
}

#[test]
fn a_block_falls_and_comes_to_rest() {
    let mut run = run(|lab, world| {
        if world.tick() == 0 {
            lab.things.insert(free(vec3(0.0, 5.0, 0.0)));
            lab.things.insert(free(vec3(3.0, 0.5, 0.0)));
        }
    });
    run.ticks(14);
    // Half a second: 1.23 m.
    let falling = run.thing(0);
    near(falling.pos, vec3(0.0, 5.0 - 1.23, 0.0), 0.05);
    near(falling.velocity, vec3(0.0, -4.9, 0.0), 0.05);
    near(run.thing(1).pos, vec3(3.0, 0.5, 0.0), 0.005);
    run.ticks(90);
    // It never falls quite straight.
    near(run.thing(0).pos, vec3(0.0, 0.5, 0.0), 0.04);
    assert_eq!(run.facts().awake, 0);
    // Whoever sleeps costs nothing, and the game hears nothing.
    run.tick();
    assert!(run.physics.inbox().as_bytes().is_empty());
}

/// Pictures show a tick what the game sees in the next one.
#[test]
fn the_newest_tables_are_those_of_the_next_tick() {
    let mut run = run(|lab, world| {
        if world.tick() == 0 {
            for n in 0..5 {
                let thing = free(vec3(n as f32 * 0.6, 3.0 + n as f32, 0.0));
                lab.things.insert(Thing { spin: vec3(1.0, n as f32, 0.0), ..thing });
                lab.upright.insert(Upright {
                    pos: vec3(9.0 + 0.6 * n as f32, 0.6 + n as f32 * 1.2, 0.0),
                    size: 1.0,
                    solid: Asset::BLOCK,
                    ..Upright::default()
                });
            }
            lab.plain.insert(Plain { pos: vec3(5.0, 3.0, 0.0), body: Body::FREE });
        }
    });
    for _ in 0..60 {
        let expected = run.digest();
        let inbox = run.physics.inbox().clone();
        assert!(!inbox.as_bytes().is_empty());
        run.tick();
        // The game did nothing but take over what the engine says.
        assert_eq!(run.game.with_tables(|tables| tables.digest()), expected);
    }
}

#[test]
fn the_game_has_the_last_word() {
    let mut run = run(|lab, world| match world.tick() {
        0 => {
            lab.things.insert(free(vec3(0.0, 10.0, 0.0)));
            lab.things.insert(free(vec3(5.0, 0.5, 0.0)));
        }
        // Somewhere else, with another speed.
        20 => {
            let id = lab.things.ids()[0];
            let thing = lab.things.get_mut(id).unwrap();
            *thing.pos = vec3(0.0, 20.0, 0.0);
            *thing.velocity = vec3(3.0, 6.0, 0.0);
        }
        // This one sleeps by then.
        70 => {
            let id = lab.things.ids()[1];
            *lab.things.get_mut(id).unwrap().velocity = vec3(0.0, 5.0, 0.0);
        }
        _ => {}
    });
    run.ticks(20);
    let thing = run.thing(0);
    near(thing.pos, vec3(0.1, 20.2, 0.0), 0.02);
    near(thing.velocity, vec3(3.0, 6.0 - 0.327, 0.0), 0.01);
    run.ticks(49);
    assert!(run.thing(1).pos.y < 0.51);
    run.ticks(5);
    assert!(run.thing(1).pos.y > 0.9, "{:?}", run.thing(1));
}

#[test]
fn a_lift_takes_along_and_a_door_pushes() {
    let mut run = run(|lab, world| {
        let seconds = world.time() as f32;
        if world.tick() == 0 {
            let lift = Thing { body: Body::MOVED, size: vec3(3.0, 0.2, 3.0), pos: vec3(0.0, 0.1, 0.0), ..block() };
            lab.things.insert(lift);
            lab.things.insert(free(vec3(0.0, 0.7, 0.0)));
            let door = Thing { body: Body::MOVED, size: vec3(0.2, 2.0, 2.0), pos: vec3(8.0, 1.0, 0.0), ..block() };
            lab.things.insert(door);
            lab.things.insert(free(vec3(9.0, 0.5, 0.0)));
        } else {
            let ids = [lab.things.ids()[0], lab.things.ids()[2]];
            // Up and to the side.
            *lab.things.get_mut(ids[0]).unwrap().pos = vec3(-seconds, 0.1 + seconds, 0.0);
            *lab.things.get_mut(ids[1]).unwrap().pos = vec3(8.0 + seconds, 1.0, 0.0);
        }
    });
    run.ticks(60);
    let [lift, load, door, pushed] = [0, 1, 2, 3].map(|row| run.thing(row));
    near(lift.pos, vec3(-2.0, 2.1, 0.0), 0.001);
    near(load.pos, lift.pos + vec3(0.0, 0.6, 0.0), 0.12);
    assert!(load.velocity.y > 0.9 && load.velocity.x < -0.9);
    near(door.pos, vec3(10.0, 1.0, 0.0), 0.001);
    near(pushed.pos, vec3(10.6, 0.5, 0.0), 0.05);
}

/// With another `jump`, a door is simply somewhere else, and hits nobody on its way.
#[test]
fn a_moved_body_can_jump() {
    let mut run = run(|lab, world| {
        if world.tick() == 0 {
            let wall = Thing { body: Body::MOVED, size: vec3(0.2, 2.0, 2.0), pos: vec3(0.0, 1.0, 0.0), ..block() };
            lab.things.insert(wall);
            lab.things.insert(free(vec3(2.0, 0.5, 0.0)));
        }
        if world.tick() == 10 {
            let id = lab.things.ids()[0];
            let wall = lab.things.get_mut(id).unwrap();
            wall.pos.x = 5.0;
            *wall.jump += 1;
        }
    });
    run.ticks(30);
    assert_eq!(run.thing(0).pos.x, 5.0);
    near(run.thing(1).pos, vec3(2.0, 0.5, 0.0), 0.005);
}

/// What sleeps on something wakes up when that goes away or somewhere else.
#[test]
fn nothing_hangs_in_the_air() {
    for way in 0..3 {
        let mut run = run(move |lab, world| match world.tick() {
            0 => {
                let id = lab.things.insert(Thing { pos: vec3(0.0, 2.0, 0.0), ..block() });
                assert_eq!(lab.things.row(id), Some(0));
                lab.things.insert(free(vec3(0.0, 3.0, 0.0)));
            }
            100 => {
                let id = lab.things.ids()[0];
                match way {
                    0 => drop(lab.things.remove(id)),
                    1 => lab.things.get_mut(id).unwrap().pos.x = 5.0,
                    _ => *lab.things.get_mut(id).unwrap().body = Body::NONE,
                }
            }
            _ => {}
        });
        run.ticks(99);
        assert_eq!(run.facts().awake, 0);
        run.ticks(60);
        // After a removal, the last row took the place of the first one.
        let row = if way == 0 { 0 } else { 1 };
        near(run.thing(row).pos, vec3(0.0, 0.5, 0.0), 0.02);
    }
}

#[test]
fn turning_follows_the_column() {
    let mut run = run(|lab, world| {
        if world.tick() == 0 {
            // All of them stand on an edge and would tip over.
            let tilted = |x: f32| vec3(x, 1.55, 0.0);
            lab.things.insert(Thing { pos: vec3(0.0, 0.5, 0.0), size: Vec3::ONE, ..block() });
            lab.things.insert(free(tilted(0.7)));
            lab.things.insert(Thing { pos: vec3(4.0, 0.5, 0.0), ..block() });
            lab.plain.insert(Plain { pos: tilted(4.45), body: Body::FREE });
            lab.things.insert(Thing { pos: vec3(8.0, 0.5, 0.0), ..block() });
            let upright = Upright { angle: 0.3, size: 1.0, solid: Asset::BLOCK, body: Body::FREE, pos: tilted(8.45) };
            lab.upright.insert(upright);
        }
    });
    run.ticks(60);
    assert!(run.thing(1).pos.y < 0.6, "it fell down: {:?}", run.thing(1));
    run.game.with_tables(|tables| {
        run.physics.newest(tables).look(|tables| {
            let place = |name: &str| {
                let table = tables.get(name).unwrap();
                table.column("pos").unwrap().read::<Vec3>().unwrap().next().unwrap()
            };
            near(place("Plain"), vec3(4.45, 1.5, 0.0), 0.02);
            near(place("Upright"), vec3(8.45, 1.5, 0.0), 0.02);
            let angle = tables.get("Upright").unwrap().column("angle").unwrap().read::<f32>().unwrap().next().unwrap();
            assert!((angle - 0.3).abs() < 0.01, "{angle}");
        });
    });
}

#[test]
fn touches_are_told_to_those_who_ask() {
    let (notes, script) = paper::<Vec<(u64, usize, Option<usize>, Touch)>>();
    let mut run = run(move |lab, world| {
        if world.tick() == 0 {
            // Falls on the ground from 1.25 m: 4.9 m/s.
            lab.things.insert(Thing { touch: true, ..free(vec3(0.0, 1.75, 0.0)) });
            // Nobody asked here.
            lab.things.insert(free(vec3(3.0, 1.75, 0.0)));
            // A zone, and what falls through it.
            let zone = Thing { body: Body::ZONE, pos: vec3(6.0, 1.5, 0.0), size: vec3(2.0, 1.0, 2.0), ..block() };
            lab.things.insert(Thing { touch: true, ..zone });
            lab.things.insert(Thing { size: Vec3::splat(0.4), ..free(vec3(6.0, 3.0, 0.0)) });
        }
        for touch in world.touches() {
            let row = |id: Option<Id<Thing>>| id.and_then(|id| lab.things.row(id));
            script.borrow_mut().push((world.tick(), row(touch.row()).unwrap(), row(touch.other()), *touch));
        }
    });
    run.ticks(60);
    let notes = notes.borrow();
    let of = |row: usize| notes.iter().filter(move |n| n.1 == row).collect::<Vec<_>>();
    let fallen = of(0);
    let (_, _, other, touch) = fallen[0];
    assert!(touch.begins && other.is_none());
    assert!((touch.speed - 4.9).abs() < 0.3, "{touch:?}");
    near(touch.normal, Vec3::Y, 0.01);
    assert!(touch.point.y.abs() < 0.1);
    assert_eq!(of(1).len(), 0);
    let zone = of(2);
    assert_eq!(zone.len(), 2, "{zone:?}");
    assert!(zone.iter().all(|n| n.2 == Some(3)));
    assert!(zone[0].3.begins && !zone[1].3.begins && zone[1].0 > zone[0].0);
    assert_eq!((zone[0].3.speed, zone[0].3.normal), (0.0, Vec3::ZERO));
}

/// Whoever touches something that disappears has to hear about it.
#[test]
fn a_touch_ends_when_one_side_is_removed() {
    let (notes, script) = paper::<Vec<(bool, bool)>>();
    let mut run = run(move |lab, world| {
        if world.tick() == 0 {
            lab.things.insert(Thing { touch: true, ..free(vec3(0.0, 0.5, 0.0)) });
            lab.things.insert(free(vec3(0.0, 1.5, 0.0)));
        }
        if world.tick() == 5 {
            lab.things.remove(lab.things.ids()[1]);
        }
        let first = lab.things.ids()[0];
        for touch in world.touches().iter().filter(|t| t.other::<Thing>().is_some()) {
            assert_eq!(touch.row(), Some(first));
            script.borrow_mut().push((touch.begins, world.tick() > 5));
        }
    });
    run.ticks(20);
    assert_eq!(*notes.borrow(), [(true, false), (false, true)]);
}

#[test]
fn questions_are_answered_in_the_next_tick() {
    let (notes, script) = paper::<Vec<Hit>>();
    let (found, script_2) = paper::<Vec<usize>>();
    let mut run = run(move |lab, world| match world.tick() {
        0 => {
            for x in [10.0, 5.0, 20.0] {
                lab.things.insert(Thing { pos: vec3(x, 0.5, 0.0), ..block() });
            }
            let zone = Thing { body: Body::ZONE, size: Vec3::splat(4.0), ..block() };
            lab.things.insert(zone);
        }
        1 => {
            let me = lab.things.ids()[1];
            let start = vec3(0.0, 0.5, 0.0);
            world.cast(Cast::ray(start, Vec3::X * 100.0).number(1));
            world.cast(Cast::ray(start, Vec3::X * 100.0).past(me).number(2));
            world.cast(Cast::ball(0.25, start, Vec3::X * 100.0).number(3));
            // Too short, up into the sky, and one that starts inside.
            world.cast(Cast::ray(start, Vec3::X * 3.0).number(4));
            world.cast(Cast::ray(start, Vec3::Y * 100.0).number(5));
            world.cast(Cast::ray(vec3(5.0, 0.5, 0.0), Vec3::X).number(6));
            world.cast(Cast::ray(vec3(0.0, 3.0, 9.0), Vec3::NEG_Y * 10.0).number(7));
            // Without a way.
            world.cast(Cast::ray(vec3(5.0, 0.5, 0.0), Vec3::ZERO).number(8));
            world.look_around(9, vec3(6.0, 0.5, 0.0), 4.0, 10);
            world.look_around(10, vec3(6.0, 0.5, 0.0), 40.0, 2);
        }
        2 => {
            script.borrow_mut().extend(world.hits());
            for answer in world.found() {
                script_2.borrow_mut().push(answer.number as usize);
                script_2.borrow_mut().extend(answer.rows::<Thing>().map(|id| lab.things.row(id).unwrap()));
            }
        }
        _ => assert!(world.hits().is_empty() && world.found().is_empty()),
    });
    run.ticks(4);
    let hits = notes.borrow();
    let hit = |number: u32| hits.iter().find(|h| h.number == number);
    let first = hit(1).unwrap();
    assert!((first.distance - 4.5).abs() < 1e-4 && first.row::<Thing>().is_some());
    near(first.point, vec3(4.5, 0.5, 0.0), 1e-4);
    near(first.normal, Vec3::NEG_X, 1e-4);
    assert!((hit(2).unwrap().distance - 9.5).abs() < 1e-4);
    assert!((hit(3).unwrap().distance - 4.25).abs() < 1e-3, "{:?}", hit(3));
    near(hit(3).unwrap().point, vec3(4.5, 0.5, 0.0), 0.01);
    assert!(hit(4).is_none() && hit(5).is_none());
    for inside in [6, 8] {
        assert_eq!((hit(inside).unwrap().distance, hit(inside).unwrap().normal), (0.0, Vec3::ZERO));
    }
    // The ground belongs to nobody.
    assert!((hit(7).unwrap().distance - 3.0).abs() < 1e-4 && hit(7).unwrap().row::<Thing>().is_none());
    assert_eq!(*found.borrow(), [9, 1, 0, 10, 1, 0]);
}

/// What stands still or is moved by the game stops a camera. Whatever flies around does not.
#[test]
fn a_camera_keeps_out_of_walls() {
    let mut run = run(|lab, world| {
        if world.tick() == 0 {
            for thing in [
                person(vec3(0.0, 0.0, 0.0)),
                free(vec3(2.0, 0.5, 0.0)),
                person(vec3(3.0, 0.0, 0.0)),
                Thing { pos: vec3(4.0, 0.5, 0.0), body: Body::ZONE, ..block() },
                Thing { pos: vec3(10.0, 0.5, 0.0), ..block() },
                Thing { pos: vec3(0.0, 0.5, 10.0), body: Body::MOVED, ..block() },
            ] {
                lab.things.insert(thing);
            }
        }
    });
    run.ticks(2);
    run.game.with_tables(|tables| {
        let table = tables.get("Thing").unwrap();
        let past = |row: usize| (table.info.number, table.ids()[row]);
        let part = |way: Vec3, past| run.physics.free_part(tables, vec3(0.0, 0.5, 0.0), way, 0.5, past);
        assert!((part(Vec3::X * 18.0, past(0)) - 0.5).abs() < 1e-3);
        assert!((part(Vec3::Z * 18.0, past(0)) - 0.5).abs() < 1e-3);
        assert!((part(Vec3::X * 9.0, past(0)) - 1.0).abs() < 1e-6);
        assert_eq!(part(Vec3::X * 18.0, past(4)), 1.0, "somebody follows a wall");
        for nonsense in [Vec3::ZERO, Vec3::splat(f32::NAN), Vec3::splat(f32::INFINITY), Vec3::splat(f32::MAX)] {
            assert_eq!(part(nonsense, past(0)), 1.0);
        }
    });
}

/// A game that does not make sense gets notes, and everything else goes on.
#[test]
fn rows_without_sense_have_no_body() {
    let bad: Vec<(&str, Thing)> = vec![
        ("no body of the kind 9", Thing { body: Body(9), ..block() }),
        ("no solid form with the number 77", Thing { look: Asset(77), ..block() }),
        ("no solid form with the number 0", Thing { look: Asset(0), ..block() }),
        ("further than", Thing { pos: vec3(1e30, 0.0, 0.0), ..block() }),
        ("has no direction", Thing { turn: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), ..block() }),
        ("is no size", Thing { size: vec3(1.0, 0.0, 1.0), ..block() }),
        ("is no size", Thing { size: vec3(1.0, 1e9, 1.0), ..block() }),
        ("is no size", Thing { size: Vec3::splat(200.0), ..free(Vec3::ZERO) }),
        ("mass", Thing { mass: -1.0, ..free(Vec3::ZERO) }),
        ("mass", Thing { mass: f32::NAN, ..free(Vec3::ZERO) }),
        ("friction", Thing { friction: f32::INFINITY, ..free(Vec3::ZERO) }),
        ("bounce", Thing { bounce: 7.0, ..free(Vec3::ZERO) }),
        ("no solid form with the number 7", Thing { look: Asset::PLANE, ..person(Vec3::ZERO) }),
    ];
    for (what, thing) in bad {
        let mut run = run(move |lab, world| {
            if world.tick() == 0 {
                lab.things.insert(thing);
                lab.things.insert(free(vec3(30.0, 2.0, 0.0)));
                lab.things.insert(thing);
            }
        });
        run.ticks(60);
        assert_eq!(run.facts().bodies, 1, "{what}");
        near(run.thing(1).pos, vec3(30.0, 0.5, 0.0), 0.02);
        assert_eq!(run.notes.len(), 1, "{:?}", run.notes);
        assert!(run.notes[0].contains(what), "{what}: {}", run.notes[0]);
    }
}

/// Extreme values that are allowed must not break anything either.
#[test]
fn extremes_stay_harmless() {
    let mut run = run(|lab, world| {
        if world.tick() == 0 {
            lab.things.insert(Thing { velocity: Vec3::splat(3e38), ..free(vec3(0.0, 5.0, 0.0)) });
            lab.things.insert(Thing { spin: Vec3::splat(-3e38), ..free(vec3(9.0, 5.0, 0.0)) });
            lab.things.insert(Thing { mass: 1e7, size: Vec3::splat(0.01), ..free(vec3(18.0, 5.0, 0.0)) });
            lab.things.insert(Thing { mass: 0.001, size: Vec3::splat(100.0), ..free(vec3(200.0, 60.0, 0.0)) });
            // All in one place.
            for _ in 0..100 {
                lab.things.insert(free(vec3(-30.0, 1.0, 0.0)));
            }
            lab.things.insert(Thing { walk: Vec3::splat(3e38), ..person(vec3(-60.0, 0.0, 0.0)) });
        }
        // Falls out of the world.
        if world.tick() == 5 {
            lab.things.insert(Thing { velocity: Vec3::X * 400.0, ..free(vec3(15_990.0, 5.0, 0.0)) });
        }
    });
    run.ticks(120);
    for row in 0..105 {
        let thing = run.thing(row);
        assert!(thing.pos.is_finite() && thing.velocity.length() < 500.0, "{row}: {thing:?}");
    }
    assert!(run.notes.iter().any(|n| n.contains("further than")), "{:?}", run.notes);
}

#[test]
fn there_are_limits() {
    let mut run = run(|lab, world| {
        if world.tick() == 0 {
            for n in 0..20_000 {
                let pos = vec3((n % 200) as f32 * 1.5, 0.5, (n / 200) as f32 * 1.5);
                lab.things.insert(if n % 2 == 0 { free(pos) } else { Thing { pos, ..block() } });
            }
        }
        if world.tick() == 1 {
            for number in 0..5000 {
                world.cast(Cast::ray(Vec3::Y * 10.0, Vec3::NEG_Y * 20.0).number(number));
                world.look_around(number, Vec3::ZERO, 1e30, 1000);
            }
        }
        if world.tick() == 2 {
            assert_eq!(world.hits().len(), 512);
            // Each of these looks at 900 bodies.
            assert!((60..90).contains(&world.found().len()), "{}", world.found().len());
            lab.things.clear();
        }
    });
    assert_eq!(run.facts().bodies, MAX_FREE + 10_000);
    const { assert!(MAX_FREE + 10_000 < MAX_BODIES) };
    run.ticks(1);
    assert!(run.notes.iter().any(|n| n.contains("too many bodies")));
    assert!(run.notes.iter().any(|n| n.contains("questions")));
    run.tick();
    assert_eq!(run.facts().bodies, 0);
}

/// The scenery costs time and memory, so games without bodies do not get it.
#[test]
fn scenery_is_made_when_it_is_needed() {
    let scenery = || vec![Solid::ground(100.0)];
    let mut run = run_in(scenery, 1, |lab, world| {
        if world.tick() == 3 {
            lab.things.insert(block());
        }
    });
    run.ticks(2);
    assert_eq!(run.facts().scenery, 0);
    run.tick();
    assert_eq!(run.facts().scenery, 1);
}
