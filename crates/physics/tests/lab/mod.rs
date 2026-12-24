//! A game whose rules are written by each test, and the engine around it.

#![allow(dead_code)]

use std::cell::RefCell;

use headless::native::NativeGame;
use physics::{Facts, Physics, Solid};
use runtime::Start;
use sdk::prelude::*;

/// Every column that a body can have.
#[table]
pub struct Thing {
    #[field(position)]
    pub pos: Vec3,
    #[field(rotation)]
    pub turn: Quat,
    #[field(scale)]
    pub size: Vec3,
    #[field(look)]
    pub look: Asset,
    #[field(jump)]
    pub jump: u8,
    #[field(body)]
    pub body: Body,
    #[field(velocity)]
    pub velocity: Vec3,
    #[field(spin)]
    pub spin: Vec3,
    #[field(mass)]
    pub mass: f32,
    #[field(friction)]
    pub friction: f32,
    #[field(bounce)]
    pub bounce: f32,
    #[field(walk)]
    pub walk: Vec3,
    #[field(ground)]
    pub ground: bool,
    #[field(touch)]
    pub touch: bool,
}

/// As few columns as possible.
#[table]
pub struct Plain {
    #[field(position)]
    pub pos: Vec3,
    #[field(body)]
    pub body: Body,
}

/// Turns only around the vertical axis.
#[table]
pub struct Upright {
    #[field(position)]
    pub pos: Vec3,
    #[field(rotation)]
    pub angle: f32,
    #[field(scale)]
    pub size: f32,
    #[field(solid)]
    pub solid: Asset,
    #[field(body)]
    pub body: Body,
}

#[game]
pub struct Lab {
    pub things: Table<Thing>,
    pub plain: Table<Plain>,
    pub upright: Table<Upright>,
}

type Script = Box<dyn FnMut(&mut Lab, &mut World)>;
thread_local! {
    static SCRIPT: RefCell<Option<Script>> = const { RefCell::new(None) };
}

fn play(lab: &mut Lab, world: &mut World) {
    let mut script = SCRIPT.take().expect("a script");
    script(lab, world);
    SCRIPT.set(Some(script));
}

impl Game for Lab {
    fn start(&mut self, world: &mut World) {
        play(self, world);
    }
    fn tick(&mut self, world: &mut World) {
        play(self, world);
    }
}

/// A block of one metre that rests in the middle.
pub fn block() -> Thing {
    Thing {
        pos: Vec3::ZERO,
        turn: Quat::IDENTITY,
        size: Vec3::ONE,
        look: Asset::BLOCK,
        body: Body::RESTS,
        friction: 0.6,
        touch: false,
        ..Thing::default()
    }
}

/// A free block.
pub fn free(pos: Vec3) -> Thing {
    Thing { pos, body: Body::FREE, ..block() }
}

pub fn person(pos: Vec3) -> Thing {
    Thing { pos, body: Body::CHARACTER, look: Asset::FIGURE, ..block() }
}

/// A game and its bodies.
pub struct Run {
    pub game: NativeGame<Lab>,
    pub physics: Physics,
    ticks: u64,
    /// Everything that the author would have been told.
    pub notes: Vec<String>,
}

/// Starts a game that calls `script` in `start` and in every tick, on level ground.
pub fn run(script: impl FnMut(&mut Lab, &mut World) + 'static) -> Run {
    run_in(|| vec![Solid::ground(1000.0)], 1, script)
}

pub fn run_in(
    scenery: impl FnOnce() -> Vec<Solid> + Send + 'static,
    threads: usize,
    script: impl FnMut(&mut Lab, &mut World) + 'static,
) -> Run {
    SCRIPT.set(Some(Box::new(script)));
    let game = NativeGame::start(Start::default()).unwrap();
    let mut run = Run { game, physics: Physics::new(Box::new(scenery), threads), ticks: 0, notes: Vec::new() };
    run.advance();
    run
}

impl Run {
    fn advance(&mut self) {
        let (game, physics) = (&self.game, &mut self.physics);
        game.with_tables(|tables| physics.advance(tables, self.ticks, game.commands().accepted())).unwrap();
        self.notes.extend(physics.take_notes());
    }

    pub fn tick(&mut self) {
        self.ticks += 1;
        self.game.tick(self.physics.inbox()).unwrap();
        self.advance();
    }

    pub fn ticks(&mut self, count: u32) -> &mut Run {
        (0..count).for_each(|_| self.tick());
        self
    }

    pub fn facts(&self) -> Facts {
        self.physics.facts()
    }

    /// One row of the table `Thing` as the game sees it at the next tick.
    pub fn thing(&self, row: usize) -> Seen {
        self.game.with_tables(|tables| {
            self.physics.newest(tables).look(|tables| {
                let table = tables.get("Thing").unwrap();
                let three = |name: &str| table.column(name).unwrap().read::<Vec3>().unwrap().nth(row).unwrap();
                Seen {
                    pos: three("pos"),
                    velocity: three("velocity"),
                    turn: table.column("turn").unwrap().read::<Quat>().unwrap().nth(row).unwrap(),
                    ground: table.column("ground").unwrap().read::<u8>().unwrap().nth(row).unwrap() == 1,
                }
            })
        })
    }

    /// Everything that the next tick will see, as one number.
    pub fn digest(&self) -> [u8; 32] {
        self.game.with_tables(|tables| self.physics.newest(tables).look(|tables| tables.digest()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub pos: Vec3,
    pub velocity: Vec3,
    pub turn: Quat,
    pub ground: bool,
}

pub fn near(a: Vec3, b: Vec3, off: f32) {
    assert!((a - b).length() <= off, "{a} is not {b}");
}

impl Seen {
    pub fn up(&self) -> f32 {
        (self.turn * Vec3::Y).y
    }
}
