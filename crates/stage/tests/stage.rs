//! A stage that lived through many ticks must show the same as a new one that only sees the last state of the game.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use bytemuck::bytes_of;
use game_interface::description::{Column, Description, Kind, Role, Table};
use game_interface::{RowId, VERSION, looks};
use glam::{Quat, Vec3, vec3};
use gpu::testing::{Shared, shared};
use gpu::{Backend, Texture};
use renderer::{Camera, Detail, Position, Renderer, Scene, Settings, Shot};
use runtime::{Source, Tables, Values};
use stage::{Looks, MAX_ROWS, Stage, reach};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Thing {
    place: Vec3,
    turn: Quat,
    angle: f32,
    scale: Vec3,
    look: u64,
    colour: u32,
    jumps: u64,
}

const THING: Thing = Thing {
    place: Vec3::ZERO,
    turn: Quat::IDENTITY,
    angle: 0.0,
    scale: Vec3::ONE,
    look: looks::BLOCK,
    colour: 0xFF_FF_FF,
    jumps: 0,
};

/// Name, columns with their roles, and the rows in some order.
type Rows = Vec<(RowId, Thing)>;
struct World {
    description: Description,
    tables: Vec<Rows>,
    /// The bytes of each column of each table.
    stored: Vec<(Vec<RowId>, Vec<Vec<u8>>)>,
}

const FULL: [(Role, Kind); 6] = [
    (Role::Jump, Kind::U8),
    (Role::Colour, Kind::U32),
    (Role::Scale, Kind::Vec3),
    (Role::Position, Kind::Vec3),
    (Role::Look, Kind::Asset),
    (Role::Rotation, Kind::Quat),
];
/// The other kinds of rotation, scale and jump, and white as the only colour.
const SHORT: [(Role, Kind); 5] = [
    (Role::Position, Kind::Vec3),
    (Role::Rotation, Kind::F32),
    (Role::Scale, Kind::F32),
    (Role::Look, Kind::Asset),
    (Role::Jump, Kind::U32),
];

impl World {
    /// Tables with different columns. Nobody can see the last one.
    fn new() -> World {
        let hidden = [(Role::Position, Kind::Vec3)];
        let tables = [("full", &FULL[..]), ("short", &SHORT[..]), ("hidden", &hidden[..])];
        let tables = tables.into_iter().zip(1..).map(|((name, columns), number)| Table {
            name: name.into(),
            number,
            marks: 0,
            columns: columns
                .iter()
                .zip(1..)
                .map(|((role, kind), number)| Column {
                    name: format!("{role:?}"),
                    number,
                    kind: *kind,
                    size: kind.size().unwrap(),
                    role: Some(*role),
                    of: 0,
                })
                .collect(),
        });
        let description = Description { version: VERSION, ticks: 30, tables: tables.collect() };
        World { tables: vec![Vec::new(); 3], stored: vec![Default::default(); 3], description }
    }

    fn look<R>(&mut self, work: impl FnOnce(&Tables<'_>) -> R) -> R {
        for ((ids, columns), (rows, info)) in
            self.stored.iter_mut().zip(self.tables.iter().zip(&self.description.tables))
        {
            *ids = rows.iter().map(|(id, _)| *id).collect();
            *columns = info.columns.iter().map(|c| rows.iter().flat_map(|(_, t)| bytes(c, t)).collect()).collect();
        }
        work(&Tables::new(&self.description, &Stored(&self.description, &self.stored)))
    }
}

struct Stored<'a>(&'a Description, &'a [(Vec<RowId>, Vec<Vec<u8>>)]);
impl Source for Stored<'_> {
    fn ids(&self, table: usize) -> &[RowId] {
        &self.1[table].0
    }
    fn values(&self, table: usize, column: usize) -> Values<'_> {
        let size = usize::from(self.0.tables[table].columns[column].size);
        Values::new(&self.1[table].1[column], size, size)
    }
}

fn bytes(column: &Column, thing: &Thing) -> Vec<u8> {
    let Thing { place, turn, angle, scale, look, colour, jumps } = thing;
    match (column.role.unwrap(), column.kind) {
        (Role::Position, _) => bytes_of(place).to_vec(),
        (Role::Rotation, Kind::F32) => bytes_of(angle).to_vec(),
        (Role::Rotation, _) => bytes_of(turn).to_vec(),
        (Role::Scale, Kind::F32) => bytes_of(&scale.x).to_vec(),
        (Role::Scale, _) => bytes_of(scale).to_vec(),
        (Role::Look, _) => bytes_of(look).to_vec(),
        (Role::Colour, _) => bytes_of(colour).to_vec(),
        (Role::Jump, kind) => jumps.to_le_bytes()[..usize::from(kind.size().unwrap())].to_vec(),
        (role, _) => unreachable!("the stage does not look at {role:?}"),
    }
}

/// Scene and stage of one game, and a way to see them.
struct Show {
    scene: Scene,
    stage: Stage,
}
impl Show {
    fn new() -> Show {
        let mut scene = Scene::new();
        let stage = Stage::new(Looks::new(&mut scene).unwrap());
        Show { scene, stage }
    }
    /// The state of the game without any history.
    fn only(world: &mut World) -> Show {
        let mut show = Show::new();
        show.update(world);
        show
    }
    fn update(&mut self, world: &mut World) {
        world.look(|tables| self.stage.update(tables, &mut self.scene)).unwrap();
    }
}

struct Painter {
    gpu: Shared,
    renderer: Renderer,
    picture: Texture,
}
impl Painter {
    fn new() -> Painter {
        let gpu = shared(Backend::Warp);
        let renderer = Renderer::new(&gpu, &Settings::default()).unwrap();
        let picture = Renderer::picture(&gpu, 160, 90).unwrap();
        Painter { gpu, renderer, picture }
    }
    fn paint(&mut self, show: &mut Show, blend: f32) -> Vec<u8> {
        show.scene.blend = blend;
        self.renderer.load(&self.gpu, &mut show.scene).unwrap();
        let at = |x, y, z| Position::near(vec3(x, y, z)).unwrap();
        let camera = Camera::new(at(0.0, 9.0, 16.0)).looking_at(at(0.0, 0.0, 0.0));
        let shot = Shot { camera, detail: Detail::default(), picture: &self.picture, overlay: true };
        self.renderer.draw(&self.gpu, &mut show.scene, &[shot]).unwrap();
        self.gpu.read_texture(&self.picture).unwrap()
    }
}

struct Random(u32);
impl Random {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }
    fn below(&mut self, end: usize) -> usize {
        (self.unit() * end as f32) as usize
    }
    fn vector(&mut self, size: f32) -> Vec3 {
        Vec3::from_array([0; 3].map(|_| (self.unit() * 2.0 - 1.0) * size))
    }
    fn thing(&mut self) -> Thing {
        Thing {
            place: self.vector(9.0) * vec3(1.0, 0.3, 1.0),
            turn: Quat::from_axis_angle(self.vector(1.0).normalize_or(Vec3::Y), self.unit() * 6.0),
            angle: self.unit() * 6.0 - 3.0,
            scale: Vec3::splat(0.6) + self.vector(0.4),
            look: 1 + self.below(8) as u64,
            colour: (self.unit() * 16_777_215.0) as u32,
            jumps: 0,
        }
    }
}

/// What a row should look like half-way between two ticks.
fn half_way(old: &Thing, new: &Thing) -> Thing {
    if old.jumps != new.jumps {
        return *new;
    }
    let angles = [old, new].map(|t| Quat::from_rotation_y(t.angle));
    let (_, angle) = angles[0].lerp(angles[1], 0.5).to_axis_angle();
    let axis = angles[0].lerp(angles[1], 0.5).to_axis_angle().0;
    Thing {
        place: old.place.midpoint(new.place),
        turn: old.turn.lerp(new.turn, 0.5),
        angle: angle * axis.y,
        scale: old.scale.midpoint(new.scale),
        ..*new
    }
}

fn differ(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 8).count()
}

#[test]
fn many_ticks_lead_to_the_same_picture_as_the_last_one() {
    let (mut world, mut show, mut painter, mut random) = (World::new(), Show::new(), Painter::new(), Random(7));
    let (mut generation, mut gone, mut seen) = (0, [const { Vec::new() }; 3], [0; 6]);
    for tick in 0..60 {
        let before: BTreeMap<(usize, RowId), Thing> = world
            .tables
            .iter()
            .enumerate()
            .flat_map(|(t, rows)| rows.iter().map(move |(id, r)| ((t, *id), *r)))
            .collect();
        for (rows, gone) in world.tables.iter_mut().zip(&mut gone) {
            // Sometimes nothing happens at all, and what was on its way must still arrive.
            if tick % 10 == 7 {
                continue;
            }
            // At first many new ones, then as many as vanish. Now and then nearly everything goes.
            for _ in 0..if tick % 20 == 0 { 25 } else { random.below(4) } {
                let is_free = |slot| !rows.iter().any(|(id, _)| id.slot() == slot);
                // The slot of a row that is gone is used again. Rows that come back are against the rules, but who knows.
                let id = match gone.iter().position(|id: &RowId| is_free(id.slot())) {
                    Some(n) if random.below(3) == 0 => {
                        seen[5] += 1;
                        gone.swap_remove(n)
                    }
                    _ => {
                        generation += 1;
                        RowId::new((0..).find(|slot| is_free(*slot)).unwrap(), generation)
                    }
                };
                rows.push((id, random.thing()));
                seen[0] += 1;
            }
            for _ in 0..random.below(if tick % 20 == 19 { 30 } else { 4 }).min(rows.len()) {
                let place = random.below(rows.len());
                gone.push(rows.swap_remove(place).0);
                seen[1] += 1;
            }
            if tick % 7 == 3 {
                rows.reverse();
            }
            for (_, thing) in rows.iter_mut() {
                let new = random.thing();
                match random.below(8) {
                    0..3 => *thing = Thing { look: thing.look, colour: thing.colour, jumps: thing.jumps, ..new },
                    3 => *thing = Thing { jumps: thing.jumps + 1, ..new },
                    4 => *thing = Thing { look: if tick % 2 == 0 { 0 } else { new.look }, ..*thing },
                    5 => *thing = Thing { place: new.place, colour: new.colour, ..*thing },
                    _ => {}
                }
            }
        }
        // A picture between two updates would hide a mistake with several ticks in one frame, so sometimes there is none.
        if tick % 5 == 4 {
            continue;
        }
        show.update(&mut world);
        assert_eq!(show.stage.take_notes(), Vec::<String>::new());

        // Only after exactly one tick, `before` is what the last picture showed.
        if tick % 5 != 0 {
            let mut between = World::new();
            for (t, rows) in world.tables.iter().enumerate() {
                let blended = rows.iter().map(|(id, new)| match before.get(&(t, *id)) {
                    // Whoever was invisible before appears at its place.
                    Some(old) if old.look != 0 => (*id, half_way(old, new)),
                    _ => (*id, *new),
                });
                between.tables[t] = blended.collect();
            }
            let wanted = painter.paint(&mut Show::only(&mut between), 1.0);
            let got = painter.paint(&mut show, 0.5);
            assert!(differ(&wanted, &got) < 120, "tick {tick}, half-way: {} numbers differ", differ(&wanted, &got));
            seen[2] += 1;
        }
        let mut fresh = Show::only(&mut world);
        assert_eq!((show.stage.shown(), show.scene.len()), (fresh.stage.shown(), fresh.scene.len()));
        let (wanted, got) = (painter.paint(&mut fresh, 1.0), painter.paint(&mut show, 1.0));
        assert_eq!(differ(&wanted, &got), 0, "tick {tick}: {} rows are shown", show.stage.shown());
        seen[3] += 1;
        seen[4] = seen[4].max(show.stage.shown());
    }
    assert!(seen.iter().zip([200, 150, 30, 40, 40, 30]).all(|(got, least)| *got >= least), "{seen:?}");
}

/// Whatever a game writes: other rows are still there, and the author learns why some are missing.
#[test]
fn rows_that_make_no_sense_are_not_shown() {
    let odd = [
        ("full, row 1: there is no look with the number 77", Thing { look: 77, ..THING }),
        ("", Thing { look: u64::MAX, ..THING }),
        ("full, row 3: the scale (1, 0, 1) is not a size", Thing { scale: vec3(1.0, 0.0, 1.0), ..THING }),
        ("", Thing { scale: vec3(1.0, 1.0, -1.0), ..THING }),
        ("", Thing { scale: Vec3::splat(f32::MAX), ..THING }),
        ("", Thing { scale: Vec3::splat(1e-30), ..THING }),
        (
            "full, row 7: the rotation (0, 0, 0, 0) has no direction",
            Thing { turn: Quat::from_array([0.0; 4]), ..THING },
        ),
        ("", Thing { turn: Quat::from_array([1e30; 4]), ..THING }),
        ("the place (1e30, 1e30, 1e30) lies outside of the world", Thing { place: Vec3::splat(1e30), ..THING }),
        ("", Thing { place: Vec3::splat(f32::MAX), ..THING }),
    ];
    let mut world = World::new();
    world.tables[0] = vec![(RowId::new(0, 1), THING)];
    world.tables[0].extend(odd.iter().zip(1..).map(|((_, thing), n)| (RowId::new(n, n + 1), *thing)));
    let mut show = Show::new();
    show.update(&mut world);
    assert_eq!((show.stage.shown(), show.scene.len()), (1, 1));
    let notes = show.stage.take_notes();
    let wanted: Vec<_> = odd.iter().map(|(note, _)| *note).filter(|n| !n.is_empty()).collect();
    assert_eq!(notes.len(), wanted.len(), "{notes:#?}");
    for (note, wanted) in notes.iter().zip(wanted) {
        assert!(note.contains(wanted), "'{note}' instead of '{wanted}'");
    }

    // The same again is not told again, and good values make them visible.
    show.scene = Scene::new();
    let mut show = Show::only(&mut world);
    show.stage.take_notes();
    let mut painter = Painter::new();
    painter.paint(&mut show, 1.0);
    for (_, thing) in &mut world.tables[0] {
        thing.colour = 0xFF_00_00;
    }
    show.update(&mut world);
    painter.paint(&mut show, 0.5);
    assert_eq!((show.stage.shown(), show.stage.take_notes().len()), (1, 0));
    for (n, (_, thing)) in world.tables[0].iter_mut().enumerate() {
        *thing = Thing { place: Vec3::X * n as f32, ..THING };
    }
    show.update(&mut world);
    assert_eq!(show.stage.shown(), 11);
    // And nonsense makes them vanish.
    painter.paint(&mut show, 0.5);
    for ((_, thing), (_, odd)) in world.tables[0][1..].iter_mut().zip(odd) {
        *thing = odd;
    }
    show.update(&mut world);
    assert_eq!((show.stage.shown(), show.scene.len()), (1, 1));

    // Numbers that are not finite only get through where nothing else is checked.
    world.tables[0].clear();
    world.tables[1] = vec![
        (RowId::new(0, 1), Thing { angle: f32::NAN, ..THING }),
        (RowId::new(1, 2), Thing { scale: Vec3::splat(f32::INFINITY), ..THING }),
    ];
    painter.paint(&mut show, 0.5);
    show.update(&mut world);
    let notes = show.stage.take_notes();
    assert!(
        notes[0].contains("short, row 0: the angle NaN is no angle") && notes[1].contains("scale (inf)"),
        "{notes:?}"
    );
    assert_eq!(show.scene.len(), 0);
}

/// The runtime refuses such tables. If they come from somewhere else, it is still no reason to stop the program.
/// Whoever looks through the eyes of a figure does not see it from the inside.
#[test]
fn one_row_can_be_hidden() {
    let mut world = World::new();
    let id = |n| RowId::new(n, n + 1);
    for table in &mut world.tables[..2] {
        *table = (0..3).map(|n| (id(n), THING)).collect();
    }
    let mut show = Show::new();
    for (hidden, shown) in
        [(None, 6), (Some((2, id(1))), 5), (Some((2, id(2))), 5), (Some((2, id(9))), 6), (Some((9, id(1))), 6)]
    {
        show.stage.hide(hidden);
        show.update(&mut world);
        assert_eq!((show.stage.shown(), show.scene.len()), (shown, shown), "{hidden:?}");
    }
    assert_eq!(show.stage.take_notes(), [""; 0]);
}

#[test]
fn the_same_row_twice_is_an_error() {
    for twice in [vec![0, 1, 0], vec![0, 0], vec![2, 1, 0, 1]] {
        let mut world = World::new();
        world.tables[0] = (0..3).map(|n| (RowId::new(n, 1), THING)).collect();
        let mut show = Show::only(&mut world);
        world.tables[0] = twice.into_iter().map(|n| (RowId::new(n, 1), THING)).collect();
        assert!(world.look(|tables| show.stage.update(tables, &mut show.scene)).is_err());
    }
}

#[test]
fn only_so_many_rows_are_shown() {
    let mut world = World::new();
    let thing = |n: usize| (RowId::new(n as u32, 1), Thing { place: Vec3::X * n as f32 * 0.001, ..THING });
    world.tables[0] = (0..1000).map(thing).collect();
    world.tables[1] = (0..200_000).map(thing).collect();
    let mut show = Show::only(&mut world);
    assert_eq!(show.scene.len(), MAX_ROWS);
    let notes = show.stage.take_notes();
    assert!(notes.len() == 1 && notes[0].contains("has 201000 rows to show"), "{notes:?}");
    let far = world.look(reach);
    assert!((far - 131.071).abs() < 0.01, "{far}");
}

#[test]
fn a_game_without_anything_to_see_says_so_once() {
    let mut world = World::new();
    // Only the table that nobody can see.
    world.description.tables.drain(..2);
    world.tables = vec![vec![(RowId::new(0, 1), THING)]];
    world.stored = vec![Default::default()];
    let mut show = Show::only(&mut world);
    show.update(&mut world);
    let notes = show.stage.take_notes();
    assert!(notes.len() == 1 && notes[0].contains("nothing to see"), "{notes:?}");
    assert_eq!(show.scene.len(), 0);
}
