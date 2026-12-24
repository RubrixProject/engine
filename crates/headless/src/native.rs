//! A game compiled into this program, behind the same functions as a sandboxed one.
//!
//! It gets the same inbox, and its tables and commands go through the same checks. So the only
//! difference to [`runtime::Game`] is WebAssembly itself, which is what we want to measure.

use game_interface::{
    VERSION,
    description::{Column, Description, Table},
    inbox::kinds,
    records,
};
use physics::Physics;
use runtime::{
    Commands, GameError, Inbox, Limits, RowId, Seen, Source, Start, Tables, Values, check_values, digest, step,
};
use sdk::{
    Game,
    glue::{Call, TableSpec},
    native::Instance,
};

/// One running game without a sandbox. Only for our own games.
pub struct NativeGame<G> {
    instance: Instance<G>,
    description: Description,
    limits: Limits,
    start: Start,
    tick: u64,
    inbox: Vec<u8>,
    seen: Seen,
    commands: Commands,
}

impl<G: Game> NativeGame<G> {
    pub fn start(start: Start) -> Result<NativeGame<G>, GameError> {
        let mut game = NativeGame {
            instance: Instance::default(),
            description: Description {
                version: VERSION,
                ticks: G::TICKS,
                tables: G::SPECS.iter().map(table).collect(),
            },
            limits: Limits::default(),
            start,
            tick: 0,
            inbox: Vec::new(),
            seen: Seen::default(),
            commands: Commands::default(),
        };
        game.new_inbox();
        records::append(&mut game.inbox, kinds::ARGUMENT, &[game.start.argument.as_bytes()]);
        game.run(Call::Start)?;
        Ok(game)
    }
    pub fn tick(&mut self, input: &Inbox) -> Result<(), GameError> {
        self.tick += 1;
        self.new_inbox();
        self.inbox.extend_from_slice(input.as_bytes());
        self.run(Call::Tick)
    }
    pub fn commands(&self) -> &Commands {
        &self.commands
    }
    pub fn with_tables<R>(&self, look: impl FnOnce(&Tables<'_>) -> R) -> R {
        look(&Tables::new(&self.description, &View(&self.instance)))
    }
    /// See [`runtime::Game::digest`].
    pub fn digest(&self) -> [u8; 32] {
        self.with_tables(|t| digest(t, self.instance.commands()))
    }

    fn new_inbox(&mut self) {
        self.inbox.clear();
        let step = step(self.tick, self.start.seed, G::TICKS);
        records::append(&mut self.inbox, kinds::STEP, &[bytemuck::bytes_of(&step)]);
    }
    fn run(&mut self, call: Call) -> Result<(), GameError> {
        self.instance.reserve(self.inbox.len()).copy_from_slice(&self.inbox);
        self.instance.call(call, self.inbox.len());
        let view = View(&self.instance);
        check_values(&Tables::new(&self.description, &view), self.limits.rows, &mut self.seen)?;
        self.commands.read(self.instance.commands())
    }
}

/// A game with the bodies that the engine moves for it, as in the program `game-host`.
pub struct NativeWorld<G> {
    pub game: NativeGame<G>,
    pub physics: Physics,
    inbox: Inbox,
}

impl<G: Game> NativeWorld<G> {
    pub fn start(start: &supervisor::Start, threads: usize) -> Result<NativeWorld<G>, GameError> {
        Self::with_level(start, threads, None)
    }
    pub fn with_level(
        start: &supervisor::Start,
        threads: usize,
        level: Option<Vec<scenery::Solid>>,
    ) -> Result<NativeWorld<G>, GameError> {
        let supervisor::Start { seed, argument, scenery } = start.clone();
        let game = NativeGame::start(Start { seed, argument })?;
        let solids = move || {
            if let Some(level) = level {
                return level;
            }
            let Some(supervisor::Scenery { name, count, seed, open }) = scenery else { return Vec::new() };
            scenery::solids(&name, &scenery::Wish { count: count as usize, seed, open })
        };
        let physics = Physics::new(Box::new(solids), threads);
        let mut world = NativeWorld { game, physics, inbox: Inbox::new() };
        world.go_on()?;
        Ok(world)
    }
    pub fn tick(&mut self, players: &Inbox) -> Result<(), GameError> {
        self.inbox.clear();
        self.inbox.extend(players);
        self.inbox.extend(self.physics.inbox());
        self.game.tick(&self.inbox)?;
        self.go_on()
    }
    fn go_on(&mut self) -> Result<(), GameError> {
        let NativeWorld { game, physics, .. } = self;
        game.with_tables(|tables| physics.advance(tables, game.tick, game.commands.accepted()))
    }
    /// The tables with the places where the bodies are now.
    pub fn look<R>(&self, look: impl FnOnce(&Tables<'_>) -> R) -> R {
        self.game.with_tables(|tables| self.physics.newest(tables).look(look))
    }
}

struct View<'a, G>(&'a Instance<G>);

impl<G: Game> Source for View<'_, G> {
    fn ids(&self, table: usize) -> &[RowId] {
        self.0.table(table).ids()
    }
    fn values(&self, table: usize, column: usize) -> Values<'_> {
        let size = usize::from(G::SPECS[table].columns[column].size);
        Values::new(self.0.table(table).column(column).bytes(), size, size)
    }
}

fn table(spec: &TableSpec) -> Table {
    let column = |c: &sdk::glue::ColumnSpec| Column {
        name: c.name.into(),
        number: c.number,
        kind: c.kind,
        size: c.size,
        role: c.role,
        of: c.of,
    };
    Table {
        name: spec.name.into(),
        number: spec.number,
        marks: spec.marks,
        columns: spec.columns.iter().map(column).collect(),
    }
}
