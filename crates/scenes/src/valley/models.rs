//! What the 50 models of the valley look like, joined from calculated shapes. All stand on the ground at y = 0, and what
//! has a front looks along +z. If you change a size here, look at what is solid of the model, in the crate `scenery`.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use assets::{Faces, Shape, shapes};
use glam::{Mat3, Quat, Vec2, Vec3, vec3};

use scenery::random::chance;
use scenery::valley::{BULB, CONIFER_SIZES, HOUSE_SIZES, House, PLOT, ROCK_SIZES, STOREY, STREET, TREE_SIZES, trunk};

/// A box whose texture has the same size on every side: it repeats after so many metres.
fn slab(centre: Vec3, size: Vec3, metres: f32) -> Shape {
    let mut shape = shapes::block().scaled(size);
    for v in &mut shape.vertices {
        let side = v.normal.abs();
        let (wide, high) = if side.x > 0.5 {
            (size.z, size.y)
        } else if side.y > 0.5 {
            (size.x, size.z)
        } else {
            (size.x, size.y)
        };
        v.uv *= Vec2::new(wide, high) / metres;
    }
    shape.moved(centre)
}

/// A flat piece that looks along +z.
fn plate(centre: Vec3, size: Vec2, metres: f32) -> Shape {
    let flat = shapes::plane().scaled(vec3(size.x, 1.0, size.y)).with_uv(size / metres);
    flat.turned(Quat::from_rotation_x(FRAC_PI_2)).moved(centre)
}

fn rod(from: Vec3, to: Vec3, wide: f32) -> Shape {
    let way = to - from;
    let shape = coarser(shapes::cylinder(), 2).with_uv(Vec2::new(1.0, way.length() / 2.0));
    shape
        .scaled(vec3(wide, way.length(), wide))
        .turned(Quat::from_rotation_arc(Vec3::Y, way.normalize()))
        .moved((from + to) / 2.0)
}

/// Without its finest levels.
fn coarser(mut shape: Shape, without: usize) -> Shape {
    shape.levels.drain(..without.min(shape.levels.len() - 1));
    shape
}

/// Only one of its levels.
fn only(mut shape: Shape, level: usize) -> Shape {
    let level = shape.levels.swap_remove(level.min(shape.levels.len() - 1));
    shape.levels = vec![Faces { error: 0.0, ..level }];
    shape
}

/// A shape whose levels were made separately: for each its error in metres, and the finest level of all its parts.
fn steps(levels: impl IntoIterator<Item = (f32, Vec<Shape>)>) -> Shape {
    let mut whole = Shape::default();
    for (error, parts) in levels {
        let part = Shape::joined(&parts.into_iter().map(|p| only(p, 0)).collect::<Vec<_>>());
        let base = whole.vertices.len() as u32;
        whole.vertices.extend(part.vertices);
        whole.levels.extend(part.levels.into_iter().take(1).map(|level| Faces {
            solid: level.solid.iter().map(|i| i + base).collect(),
            thin: level.thin.iter().map(|i| i + base).collect(),
            error,
        }));
    }
    whole
}

/// Moves every point somewhere else. Normals follow.
fn bent(mut shape: Shape, to: impl Fn(Vec3) -> Vec3) -> Shape {
    for v in &mut shape.vertices {
        let place = v.place;
        let along = |axis: Vec3| (to(place + axis * 1e-3) - to(place - axis * 1e-3)) / 2e-3;
        let bend = Mat3::from_cols(along(Vec3::X), along(Vec3::Y), along(Vec3::Z));
        v.place = to(place);
        v.normal = (bend.inverse().transpose() * v.normal).normalize_or(v.normal);
        v.tangent = (bend * v.tangent).normalize_or_zero();
    }
    shape
}

/// Soft bumps in space, about -1 to 1.
fn lumps(place: Vec3, seed: u32) -> f32 {
    let wave = |n: u32| {
        let own = |k: u32| chance(n, k, seed) * 2.0 - 1.0;
        (place.dot(vec3(own(0), own(1), own(2)) * (2.0 + n as f32)) + own(3) * PI).sin()
    };
    (0..5).map(wave).sum::<f32>() / 3.0
}

fn at(x: f32, y: f32, z: f32) -> Vec3 {
    vec3(x, y, z)
}

// Slots of buildings.
const WALL: u8 = 0;
const ROOF: u8 = 1;
const TIMBER: u8 = 2;
const GLASS: u8 = 3;
const STONE: u8 = 4;

/// Walls and roof, with the ridge along x.
fn body(long: f32, deep: f32, high: f32, roof: f32) -> Vec<Shape> {
    let slope = roof.atan2(deep / 2.0);
    let length = (deep / 2.0 + 0.5) / slope.cos();
    let mut parts = vec![slab(at(0.0, high / 2.0, 0.0), vec3(long, high, deep), 3.0)];
    for turn in [0.0, PI] {
        let half = shapes::wedge().scaled(vec3(long, roof, deep / 2.0)).with_uv(Vec2::splat(deep / 6.0));
        let half = half.moved(at(0.0, high + roof / 2.0, deep / 4.0));
        let middle = at(0.0, high + roof - length / 2.0 * slope.sin(), length / 2.0 * slope.cos());
        let tiles = slab(Vec3::ZERO, vec3(long + 0.7, 0.16, length), 2.4).turned(Quat::from_rotation_x(slope));
        let tiles = tiles.moved(middle + at(0.0, slope.cos(), slope.sin()) * 0.07).with_slot(ROOF);
        parts.extend([half, tiles].map(|p| p.turned(Quat::from_rotation_y(turn))));
    }
    parts
}

fn window(centre: Vec3, detail: usize) -> Vec<Shape> {
    let glass = |z: f32| plate(centre + Vec3::Z * z, Vec2::new(0.84, 1.14), 1.0).with_slot(GLASS);
    let bar = |x: f32, y: f32, wide: f32, high: f32| {
        slab(centre + at(x, y, 0.045), vec3(wide, high, 0.09), 2.0).with_slot(TIMBER)
    };
    match detail {
        0 => vec![
            glass(0.03),
            bar(-0.46, 0.0, 0.1, 1.3),
            bar(0.46, 0.0, 0.1, 1.3),
            bar(0.0, 0.62, 1.02, 0.1),
            bar(0.0, -0.64, 1.16, 0.12),
            bar(0.0, 0.0, 0.06, 1.2),
            bar(0.0, 0.16, 0.9, 0.05),
        ],
        1 => vec![bar(0.0, 0.0, 1.02, 1.34), glass(0.1)],
        _ => vec![glass(0.05)],
    }
}

/// Everything on a wall that looks along +z.
fn facade(long: f32, storeys: u32, beams: bool, door: bool, detail: usize) -> Vec<Shape> {
    let across = ((long - 0.6) / 2.2).floor().max(1.0);
    let step = long / across;
    let mut parts = Vec::new();
    for storey in 0..storeys {
        let floor = 0.3 + storey as f32 * STOREY;
        for n in 0..across as u32 {
            let x = (n as f32 - (across - 1.0) / 2.0) * step;
            if door && storey == 0 && n == across as u32 / 2 {
                parts.push(slab(at(x, 1.35, 0.03), vec3(1.1, 2.1, 0.1), 1.0).with_slot(TIMBER));
                if detail < 2 {
                    parts.push(slab(at(x, 0.15, 0.5), vec3(1.8, 0.3, 1.0), 3.0).with_slot(STONE));
                }
            } else {
                parts.extend(window(at(x, floor + 1.4, 0.0), detail));
            }
        }
        if beams {
            let beam = |x: f32, y: f32, wide: f32, high: f32| {
                let place = at(x, y, 0.02);
                match detail {
                    0 | 1 => slab(place, vec3(wide, high, 0.08), 2.0),
                    _ => plate(place + Vec3::Z * 0.02, Vec2::new(wide, high), 2.0),
                }
            };
            let mut all = vec![beam(0.0, floor + STOREY - 0.1, long + 0.04, 0.2)];
            if detail < 2 {
                all.push(beam(0.0, floor + 0.62, long, 0.13));
                for n in 0..=across as u32 {
                    let x = (n as f32 / across - 0.5) * (long - 0.16);
                    all.push(beam(x, floor + STOREY / 2.0, 0.17, STOREY));
                }
                for side in [-1.0, 1.0] {
                    let brace = beam(0.0, 0.0, 0.14, 1.75).turned(Quat::from_rotation_z(side * 0.45));
                    all.push(brace.moved(at(side * (long / 2.0 - 0.5), floor + 1.6, -0.005)));
                }
            }
            parts.extend(all.into_iter().map(|b| b.with_slot(TIMBER)));
        }
    }
    parts
}

/// A house with doors and windows.
struct Built(House);

impl Built {
    fn parts(&self, detail: usize) -> Vec<Shape> {
        let House { wide, deep, storeys, roof, gable, beams } = self.0;
        let high = self.0.high();
        let mut parts = if gable {
            let turned = body(deep, wide, high, roof).into_iter();
            turned.map(|p| p.turned(Quat::from_rotation_y(FRAC_PI_2))).collect()
        } else {
            body(wide, deep, high, roof)
        };
        if detail > 2 {
            return parts;
        }
        parts.push(slab(at(0.0, 0.2, 0.0), vec3(wide + 0.12, 0.4, deep + 0.12), 3.0).with_slot(STONE));
        let (x, z) = if gable { (0.6, -deep * 0.2) } else { (wide * 0.27, 0.5) };
        let chimney = slab(at(x, high + roof * 0.75, z), vec3(0.7, roof * 0.9 + 1.0, 0.7), 3.0);
        parts.push(chimney.with_slot(STONE));
        for (n, (long, out)) in [(wide, deep), (deep, wide), (wide, deep), (deep, wide)].into_iter().enumerate() {
            let turn = Quat::from_rotation_y(n as f32 * FRAC_PI_2);
            let wall = facade(long, storeys, beams, n == 0, detail).into_iter();
            parts.extend(wall.map(|p| p.moved(Vec3::Z * out / 2.0).turned(turn)));
        }
        if gable && detail < 2 {
            // A small window below the ridge.
            parts.extend(window(at(0.0, high + roof * 0.32, deep / 2.0), detail));
        }
        parts
    }

    fn shape(&self) -> Shape {
        steps([(0.0, self.parts(0)), (0.045, self.parts(1)), (0.15, self.parts(2)), (0.5, self.parts(3))])
    }
}

/// A hall with a tower and a clock.
fn hall() -> Shape {
    let parts = |detail: usize| {
        let turned = body(16.0, 9.5, 6.4, 4.6).into_iter().map(|p| p.turned(Quat::from_rotation_y(FRAC_PI_2)));
        let mut parts: Vec<Shape> = turned.collect();
        parts.push(slab(at(0.0, 8.0, 9.6), vec3(5.0, 16.0, 5.0), 3.0));
        let spire = only(shapes::cone(), 4).with_uv(Vec2::new(8.0, 4.0)).scaled(vec3(7.4, 9.5, 7.4));
        parts.push(spire.turned(Quat::from_rotation_y(PI / 8.0)).moved(Vec3::new(0.0, 20.6, 9.6)).with_slot(ROOF));
        if detail > 2 {
            return parts;
        }
        parts.push(slab(at(0.0, 0.3, 1.8), vec3(10.0, 0.6, 21.0), 3.0).with_slot(STONE));
        parts.push(slab(at(0.0, 15.9, 9.6), vec3(5.5, 0.5, 5.5), 3.0).with_slot(STONE));
        parts.push(slab(at(0.0, 1.9, 12.1), vec3(2.2, 3.2, 0.16), 1.0).with_slot(TIMBER));
        for turn in 0..4 {
            let turn = Quat::from_rotation_y(turn as f32 * FRAC_PI_2);
            let face = only(shapes::cylinder(), 1 + detail).scaled(vec3(2.4, 0.16, 2.4));
            let face = face.turned(Quat::from_rotation_x(FRAC_PI_2)).with_slot(TIMBER);
            let hand = |x: f32, y: f32, wide: f32, high: f32| slab(at(x, y, 0.1), vec3(wide, high, 0.06), 3.0);
            let hands = [hand(0.0, 0.4, 0.1, 0.8), hand(0.28, 0.0, 0.56, 0.1)].map(|h| h.with_slot(STONE));
            let clock = [face].into_iter().chain(hands).map(|p| p.moved(at(0.0, 13.4, 2.52)).turned(turn));
            parts.extend(clock.map(|p| p.moved(at(0.0, 0.0, 9.6))));
        }
        for side in [-1.0, 1.0] {
            for n in 0..5 {
                let turn = Quat::from_rotation_y(side * FRAC_PI_2);
                let tall = [
                    slab(at(0.0, 3.6, 0.02), vec3(1.3, 3.5, 0.1), 3.0).with_slot(STONE),
                    plate(at(0.0, 3.6, 0.08), Vec2::new(1.0, 3.2), 1.0).with_slot(GLASS),
                ];
                let place = at(side * 4.75, 0.0, n as f32 * 3.0 - 6.4);
                parts.extend(tall.map(|p| p.turned(turn).moved(place)));
            }
        }
        parts
    };
    steps([(0.0, parts(0)), (0.05, parts(1)), (0.12, parts(2)), (0.5, parts(3))])
}

fn barn() -> Shape {
    let parts = |detail: usize| {
        let mut parts = body(13.0, 9.0, 4.2, 4.4);
        if detail > 1 {
            return parts;
        }
        let bar = |from: Vec2, to: Vec2, wide: f32| {
            let (middle, way) = ((from + to) / 2.0, to - from);
            let bar = slab(Vec3::ZERO, vec3(way.length(), wide, 0.08), 2.0);
            bar.turned(Quat::from_rotation_z(way.y.atan2(way.x))).moved(at(middle.x, middle.y, 4.6)).with_slot(TIMBER)
        };
        parts.push(slab(at(0.0, 1.8, 4.52), vec3(3.6, 3.4, 0.1), 2.0).with_slot(WALL));
        let (left, right, low, high) = (-1.8, 1.8, 0.15, 3.5);
        let corners = [Vec2::new(left, low), Vec2::new(right, low), Vec2::new(right, high), Vec2::new(left, high)];
        for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 0), (0, 2), (1, 3)] {
            parts.push(bar(corners[a], corners[b], 0.2));
        }
        parts.push(slab(at(0.0, 0.15, 0.0), vec3(13.1, 0.3, 9.1), 3.0).with_slot(STONE));
        parts
    };
    steps([(0.0, parts(0)), (0.1, parts(1)), (0.3, parts(2))])
}

/// Directions that are spread evenly over a ball.
fn spread(n: usize, all: usize) -> Vec3 {
    let y = 1.0 - (n as f32 + 0.5) / all as f32 * 2.0;
    let (sin, cos) = (n as f32 * 2.399_963).sin_cos();
    let flat = (1.0 - y * y).sqrt();
    vec3(cos * flat, y, sin * flat)
}

/// Bunches of leaves around something, each a card that looks outwards. They are lit as if the whole was round.
fn bunches(centre: Vec3, radii: Vec3, all: usize, size: f32, seed: u32) -> Vec<Shape> {
    let cards = (0..all).map(|n| (n, spread(n, all))).filter(|(_, out)| out.y > -0.75);
    cards
        .map(|(n, out)| {
            let own = |k: u32| chance(n as u32, k, seed) * 2.0 - 1.0;
            let looks = (out + vec3(own(0), own(1), own(2)) * 0.5).normalize_or(Vec3::Y);
            let turn = Quat::from_rotation_arc(Vec3::Y, looks) * Quat::from_rotation_y(own(3) * PI);
            let place = centre + out * radii * (0.92 + 0.1 * own(4));
            let mut card = shapes::plane().scaled(Vec3::splat(size * (1.0 + 0.25 * own(5)))).turned(turn).moved(place);
            for v in &mut card.vertices {
                v.normal = ((v.place - centre) / radii + looks * 0.3).normalize_or(out);
            }
            card.as_thin().with_slot(2)
        })
        .collect()
}

fn broad_tree(high: f32, wide: f32, seed: u32) -> Shape {
    let radii = vec3(wide / 2.0, high * 0.34, wide / 2.0);
    let centre = at(0.0, high - radii.y, 0.0);
    let stem = |level: usize| {
        let foot = trunk(high);
        let trunk = only(shapes::cylinder(), level).with_uv(Vec2::new(1.0, 2.0)).scaled(vec3(1.0, high * 0.6, 1.0));
        let trunk = bent(trunk.moved(at(0.0, high * 0.3, 0.0)), |p| {
            let up = p.y / high;
            let wide = foot * (2.0 - 2.2 * up + 1.2 * (-up * 14.0).exp());
            at(p.x * wide + 0.25 * (up * 5.0 + seed as f32).sin() * up, p.y, p.z * wide)
        });
        let mut all = vec![trunk];
        if level < 3 {
            for n in 0..4 {
                let (sin, cos) = (n as f32 * TAU / 4.0 + seed as f32).sin_cos();
                let from = at(0.0, high * (0.32 + 0.05 * n as f32), 0.0);
                all.push(only(rod(from, centre + vec3(cos, 0.0, sin) * radii * 0.7, foot * 0.8), 1));
            }
        }
        all
    };
    let core = |level: usize, size: f32| {
        let ball = only(shapes::ball(), level).with_uv(Vec2::new(4.0, 2.0) * (wide / 5.0));
        let ball = bent(ball.scaled(Vec3::splat(2.0)), |p| p * (1.0 + 0.16 * lumps(p * 2.2, seed)));
        ball.scaled(radii * size).moved(centre).with_slot(1)
    };
    let size = wide * 0.27;
    let level = |round: usize, inside: f32, cards: usize, size: f32| {
        let mut parts = stem(round);
        parts.push(core(round, inside));
        parts.extend(bunches(centre, radii, cards, size, seed));
        parts
    };
    steps([
        (0.0, level(2, 0.8, 60, size)),
        (0.05, level(3, 0.8, 60, size)),
        (0.18, level(4, 0.86, 26, size * 1.5)),
        (0.55, level(5, 1.0, 0, 0.0)),
    ])
}

fn bush(high: f32, wide: f32, seed: u32) -> Shape {
    let radii = vec3(wide / 2.0, high * 0.55, wide / 2.0);
    let centre = at(0.0, high * 0.45, 0.0);
    let level = |round: usize, inside: f32, cards: usize, size: f32| {
        let ball = only(shapes::ball(), round).with_uv(Vec2::new(2.0, 1.0));
        let ball = bent(ball.scaled(Vec3::splat(2.0)), |p| p * (1.0 + 0.2 * lumps(p * 2.0, seed)));
        let mut parts = vec![ball.scaled(radii * inside).moved(centre).with_slot(1)];
        parts.extend(bunches(centre, radii, cards, size, seed));
        parts
    };
    let size = wide * 0.4;
    steps([(0.0, level(3, 0.8, 26, size)), (0.08, level(4, 0.85, 12, size * 1.5)), (0.25, level(5, 1.0, 0, 0.0))])
}

fn conifer(high: f32, seed: u32) -> Shape {
    let layers = 5;
    let parts = |without: usize| {
        let mut parts = vec![coarser(rod(Vec3::ZERO, at(0.0, high * 0.4, 0.0), 0.05 * high), without)];
        for n in 0..layers {
            let up = n as f32 / layers as f32;
            let (wide, tall) = (high * 0.5 * (1.0 - 0.72 * up), high * 0.36 * (1.0 - 0.25 * up));
            let cone = coarser(shapes::cone(), 1 + without).with_uv(Vec2::new(5.0, 2.0) * (1.2 - up));
            // Branches hang down at their ends, some more than others.
            let cone = bent(cone, |p| {
                let (far, turn) = (p.x.hypot(p.z), p.z.atan2(p.x));
                let wave = (turn * 9.0 + n as f32).cos();
                let out = 1.0 + 0.16 * wave * (far * 2.0).powi(2);
                at(p.x * out, p.y - far * far * (0.35 + 0.2 * wave), p.z * out)
            });
            let lean = Quat::from_rotation_z(0.05 * (n as f32 * 2.4 + seed as f32).sin());
            let place = at(0.0, high * (0.12 + 0.66 * up) + tall / 2.0, 0.0);
            let turn = Quat::from_rotation_y(n as f32 * 1.9 + seed as f32);
            parts.push(cone.turned(turn).scaled(vec3(wide, tall, wide)).turned(lean).moved(place).with_slot(1));
        }
        parts
    };
    let last = only(shapes::cone(), 5).with_uv(Vec2::new(4.0, 3.0)).scaled(vec3(high * 0.46, high * 0.9, high * 0.46));
    steps([
        (0.0, parts(0)),
        (0.05, parts(1)),
        (0.14, parts(3)),
        (0.6, vec![last.moved(at(0.0, high * 0.53, 0.0)).with_slot(1)]),
    ])
}

fn rock(size: Vec3, seed: u32) -> Shape {
    let ball = coarser(shapes::ball(), 2).with_uv(Vec2::new(2.0, 1.0) * size.max_element() / 2.0);
    let rock = bent(ball, |p| {
        let lumpy = p * (1.0 + 0.32 * lumps(p * 4.0, seed) + 0.08 * lumps(p * 13.0, seed + 1));
        // It lies on a flat side.
        at(lumpy.x, lumpy.y.max(-0.22) + 0.2, lumpy.z)
    });
    rock.scaled(size)
}

/// Cards that cross each other, lit like the ground they grow on.
fn blades(high: f32, wide: f32) -> Shape {
    let cards: Vec<Shape> = (0..3)
        .map(|n| {
            let turn = Quat::from_rotation_y(n as f32 * PI / 3.0);
            let mut card = plate(at(0.0, high / 2.0, 0.0), Vec2::new(wide, high), 1.0);
            // One picture on each card. Without its upper rows, because textures repeat: the lower edge would shine
            // through there.
            card.vertices.iter_mut().for_each(|v| v.uv = Vec2::new(v.uv.x / wide, 0.05 + 0.95 * v.uv.y / high));
            card = card.turned(turn).as_thin();
            card.vertices.iter_mut().for_each(|v| v.normal = Vec3::Y);
            card
        })
        .collect();
    Shape::joined(&cards)
}

// Slots of things. Planks are the first one.
const IRON: u8 = 1;
const BLOCKS: u8 = 2;
const STRAW: u8 = 3;

fn fence() -> Shape {
    let rails = || [0.35, 0.85].map(|y| slab(at(0.0, y, 0.0), vec3(2.4, 0.1, 0.05), 2.0));
    let pickets: Vec<Shape> =
        (0..8).map(|n| slab(at(n as f32 * 0.3 - 1.05, 0.55, 0.05), vec3(0.14, 1.1, 0.04), 2.0)).collect();
    let post = slab(at(-1.2, 0.6, 0.0), vec3(0.12, 1.2, 0.12), 2.0);
    let flat = (0..8).map(|n| plate(at(n as f32 * 0.3 - 1.05, 0.55, 0.05), Vec2::new(0.16, 1.1), 2.0).as_thin());
    steps([
        (0.0, rails().into_iter().chain(pickets).chain([post.clone()]).collect()),
        (0.05, flat.chain([post]).chain(rails()).collect()),
        (0.15, rails().to_vec()),
    ])
}

fn stone_wall() -> Shape {
    let stones = (0..5).map(|n| {
        let own = |k: u32| chance(n, k, 201);
        let turn = Quat::from_rotation_y(own(0) * 0.2 - 0.1);
        let stone = slab(Vec3::ZERO, vec3(0.6, 0.16 + 0.1 * own(1), 0.52 + 0.08 * own(2)), 3.0);
        stone.turned(turn).moved(at(n as f32 * 0.6 - 1.2, 0.92, 0.0))
    });
    let wall = slab(at(0.0, 0.42, 0.0), vec3(3.0, 0.84, 0.46), 3.0);
    steps([(0.0, stones.chain([wall]).collect()), (0.1, vec![slab(at(0.0, 0.5, 0.0), vec3(3.0, 1.0, 0.5), 3.0)])])
}

fn hedge() -> Shape {
    let ball = coarser(shapes::ball(), 1).with_uv(Vec2::new(4.0, 1.0));
    let round = bent(ball, |p| {
        let cube = p / p.abs().max_element().max(1e-3) * 0.5;
        cube.lerp(p, 0.3) * (1.0 + 0.05 * lumps(p * 9.0, 7))
    });
    round.scaled(vec3(3.0, 1.3, 0.9)).moved(at(0.0, 0.55, 0.0))
}

fn case() -> Shape {
    let mut parts = vec![slab(at(0.0, 0.45, 0.0), Vec3::splat(0.84), 1.6)];
    for n in 0..12 {
        let (a, b) = ([-0.41, 0.41][n / 2 % 2], [-0.41, 0.41][n % 2]);
        let (place, size) = match n / 4 {
            0 => (at(0.0, a, b), vec3(0.9, 0.1, 0.1)),
            1 => (at(a, 0.0, b), vec3(0.1, 0.9, 0.1)),
            _ => (at(a, b, 0.0), vec3(0.1, 0.1, 0.9)),
        };
        parts.push(slab(place + Vec3::Y * 0.46, size, 1.6));
    }
    steps([(0.0, parts), (0.05, vec![slab(at(0.0, 0.45, 0.0), Vec3::splat(0.9), 1.6)])])
}

fn barrel() -> Shape {
    let size = vec3(0.66, 0.92, 0.66);
    // Four short cylinders, because the middle is wider, and a long one has no points there.
    let staves = (0..4).map(|n| {
        let part = coarser(shapes::cylinder(), 2).with_uv(Vec2::new(1.5, 0.5)).scaled(vec3(1.0, 0.25, 1.0));
        let round = bent(part.moved(at(0.0, n as f32 * 0.25 - 0.375, 0.0)), |p| {
            let wide = 0.82 + 0.18 * (p.y * PI).cos();
            at(p.x * wide, p.y, p.z * wide)
        });
        round.scaled(size).moved(at(0.0, size.y / 2.0, 0.0))
    });
    let rings = [(0.05, 0.57), (0.2, 0.632), (0.72, 0.632), (0.87, 0.57)].map(|(y, wide)| {
        coarser(shapes::cylinder(), 2).scaled(vec3(wide, 0.05, wide)).moved(at(0.0, y, 0.0)).with_slot(IRON)
    });
    Shape::joined(&staves.chain(rings).collect::<Vec<_>>())
}

fn logs() -> Shape {
    let log = |x: f32, y: f32| {
        let turn = Quat::from_rotation_x(FRAC_PI_2);
        coarser(shapes::cylinder(), 2)
            .with_uv(Vec2::new(0.5, 1.2))
            .scaled(vec3(0.34, 2.4, 0.34))
            .turned(turn)
            .moved(at(x, y, 0.0))
    };
    Shape::joined(&[
        log(-0.35, 0.17),
        log(0.0, 0.17),
        log(0.35, 0.17),
        log(-0.17, 0.46),
        log(0.18, 0.46),
        log(0.0, 0.75),
    ])
}

fn cart() -> Shape {
    let wheel = |x: f32| {
        let turn = Quat::from_rotation_z(FRAC_PI_2);
        coarser(shapes::cylinder(), 1).scaled(vec3(1.2, 0.1, 1.2)).turned(turn).moved(at(x, 0.6, 0.1))
    };
    let hub = |x: f32| {
        let turn = Quat::from_rotation_z(FRAC_PI_2);
        coarser(shapes::cylinder(), 2)
            .scaled(vec3(0.24, 0.16, 0.24))
            .turned(turn)
            .moved(at(x, 0.6, 0.1))
            .with_slot(IRON)
    };
    let hay = coarser(shapes::ball(), 2).with_uv(Vec2::new(3.0, 1.0));
    let hay = bent(hay, |p| p * (1.0 + 0.12 * lumps(p * 6.0, 5))).scaled(vec3(1.3, 1.1, 2.1)).moved(at(0.0, 1.15, 0.0));
    Shape::joined(&[
        slab(at(0.0, 0.84, 0.0), vec3(1.25, 0.1, 2.3), 2.0),
        slab(at(-0.62, 1.05, 0.0), vec3(0.06, 0.4, 2.3), 2.0),
        slab(at(0.62, 1.05, 0.0), vec3(0.06, 0.4, 2.3), 2.0),
        rod(at(-0.4, 0.8, 1.1), at(-0.35, 0.5, 2.9), 0.09),
        rod(at(0.4, 0.8, 1.1), at(0.35, 0.5, 2.9), 0.09),
        rod(at(-0.75, 0.6, 0.1), at(0.75, 0.6, 0.1), 0.09),
        wheel(-0.76),
        wheel(0.76),
        hub(-0.78),
        hub(0.78),
        hay.with_slot(STRAW),
    ])
}

fn bench() -> Shape {
    Shape::joined(&[
        slab(at(0.0, 0.46, 0.12), vec3(1.7, 0.06, 0.18), 2.0),
        slab(at(0.0, 0.46, -0.1), vec3(1.7, 0.06, 0.18), 2.0),
        slab(at(0.0, 0.8, -0.24), vec3(1.7, 0.22, 0.05), 2.0),
        slab(at(-0.65, 0.23, 0.0), vec3(0.1, 0.46, 0.44), 2.0).with_slot(IRON),
        slab(at(0.65, 0.23, 0.0), vec3(0.1, 0.46, 0.44), 2.0).with_slot(IRON),
        slab(at(-0.65, 0.65, -0.28), vec3(0.08, 0.6, 0.06), 2.0).with_slot(IRON),
        slab(at(0.65, 0.65, -0.28), vec3(0.08, 0.6, 0.06), 2.0).with_slot(IRON),
    ])
}

fn lamp() -> Shape {
    let cap = coarser(shapes::cone(), 3).scaled(vec3(0.5, 0.26, 0.5)).moved(at(0.0, 3.68, 0.0));
    let foot = coarser(shapes::cylinder(), 2).scaled(vec3(0.3, 0.4, 0.3)).moved(at(0.0, 0.2, 0.0));
    Shape::joined(&[
        rod(Vec3::ZERO, at(0.0, 3.12, 0.0), 0.1),
        foot,
        slab(at(0.0, 3.13, 0.0), vec3(0.34, 0.06, 0.34), 2.0),
        slab(BULB, vec3(0.24, 0.38, 0.24), 2.0).with_slot(1),
        cap,
    ])
}

fn signpost() -> Shape {
    let board = |y: f32, turn: f32| {
        let board = slab(at(0.42, 0.0, 0.0), vec3(1.0, 0.24, 0.05), 2.0);
        board.turned(Quat::from_rotation_y(turn)).moved(at(0.0, y, 0.0))
    };
    Shape::joined(&[rod(Vec3::ZERO, at(0.0, 2.4, 0.0), 0.12), board(2.1, 0.3), board(1.8, 2.5), board(1.5, -1.2)])
}

fn well() -> Shape {
    let round = |without: usize| coarser(shapes::cylinder(), without).with_uv(Vec2::new(2.0, 0.3));
    let roof = |slope: f32| {
        let boards = slab(Vec3::ZERO, vec3(2.5, 0.07, 1.2), 2.0).turned(Quat::from_rotation_x(slope));
        boards.moved(at(0.0, 2.95, 0.42 * slope.signum()))
    };
    Shape::joined(&[
        round(1).scaled(vec3(2.0, 0.95, 2.0)).moved(at(0.0, 0.475, 0.0)).with_slot(BLOCKS),
        round(1).scaled(vec3(1.5, 0.02, 1.5)).moved(at(0.0, 0.955, 0.0)).with_slot(IRON),
        slab(at(-0.92, 1.5, 0.0), vec3(0.14, 2.2, 0.14), 2.0),
        slab(at(0.92, 1.5, 0.0), vec3(0.14, 2.2, 0.14), 2.0),
        rod(at(-0.9, 1.9, 0.0), at(0.9, 1.9, 0.0), 0.16),
        roof(0.7),
        roof(-0.7),
    ])
}

fn stall() -> Shape {
    let post = |x: f32, z: f32, high: f32| slab(at(x, high / 2.0, z), vec3(0.09, high, 0.09), 2.0);
    let roof =
        slab(Vec3::ZERO, vec3(2.9, 0.05, 2.2), 1.6).turned(Quat::from_rotation_x(0.28)).moved(at(0.0, 2.35, 0.1));
    let front = plate(at(0.0, 1.9, 1.17), Vec2::new(2.9, 0.3), 1.6);
    Shape::joined(&[
        post(-1.3, 0.9, 2.1),
        post(1.3, 0.9, 2.1),
        post(-1.3, -0.8, 2.6),
        post(1.3, -0.8, 2.6),
        slab(at(0.0, 0.9, 0.5), vec3(2.6, 0.08, 1.0), 2.0),
        slab(at(0.0, 0.5, 0.95), vec3(2.6, 0.8, 0.05), 2.0),
        roof.with_slot(1),
        front.as_thin().with_slot(1),
    ])
}

fn bale() -> Shape {
    let turn = Quat::from_rotation_x(FRAC_PI_2);
    let round = coarser(shapes::cylinder(), 1).with_uv(Vec2::new(1.0, 1.0)).scaled(vec3(1.4, 1.2, 1.4));
    round.turned(turn).moved(at(0.0, 0.68, 0.0)).with_slot(STRAW)
}

/// All models, by their numbers in the crate `scenery`.
pub(super) fn all() -> Vec<Shape> {
    let hill = coarser(shapes::ball(), 1).with_uv(Vec2::new(60.0, 20.0));
    let street = |long: f32| slab(at(0.0, 0.02, 0.0), vec3(long, 0.06, STREET), 3.0);
    let mut all: Vec<Shape> = HOUSE_SIZES.map(|house| Built(house).shape()).into();
    let mut seed = 0;
    all.extend(TREE_SIZES.map(|[high, wide]| {
        seed += 1;
        broad_tree(high, wide, seed)
    }));
    seed = 0;
    all.extend(CONIFER_SIZES.map(|high| {
        seed += 1;
        conifer(high, seed)
    }));
    all.extend([bush(1.1, 1.5, 11), bush(1.6, 1.9, 12), bush(0.8, 1.3, 13)]);
    seed = 20;
    all.extend(ROCK_SIZES.map(|size| {
        seed += 1;
        rock(size, seed)
    }));
    all.extend([blades(0.5, 0.7), blades(0.7, 0.8), blades(0.9, 0.9)]);
    all.extend([blades(0.6, 0.7), blades(0.75, 0.9)]);
    all.extend([case(), barrel(), logs(), cart(), bench(), signpost(), well(), bale()]);
    all.extend([hall(), barn(), fence(), stone_wall(), hedge(), lamp(), stall()]);
    all.push(shapes::plane().scaled(vec3(PLOT, 1.0, PLOT)).with_uv(Vec2::splat(PLOT / 6.0)));
    all.extend([street(PLOT - STREET), street(STREET)]);
    all.push(bent(hill.scaled(Vec3::splat(2.0)), |p| p * (1.0 + 0.12 * lumps(p * 3.0, 31))));
    all
}
