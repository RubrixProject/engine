//! Bodies of a game. Rows with marked columns have one, see `contracts/docs/game-interface.md`, "Bodies". The engine
//! follows what the game writes, moves the bodies, and tells the game where they are now, what they touch, and what was
//! found on a way.
//!
//! The same tables in the same order always give the same results, on one thread or on many. Everything from a game is
//! hostile: what makes no sense or is too much has no body, and the author gets a note.
//!
//! Servers use this crate, so nothing here knows about pictures, and it never sees a game that is drawn differently.

mod forms;
mod pool;
mod rows;
mod walk;
mod world;

use std::time::{Duration, Instant};

use game_interface::command::{Cast, MOST_FOUND, Near};
use game_interface::description::Role;
use game_interface::inbox::{Hit, Inbox, RowOf, Touch};
use glam::{Quat, Vec3};
use runtime::{Brought, Command, GameError, Order, RowId, Source, Table, Tables, Values};

use rows::{Columns, Fault, Row, bytes, vec3};
use world::{Body, Kind, Motion, Owner, SOLID, WALLS, World};

pub use rows::{FAR, FASTEST, FASTEST_SPIN, HEAVIEST, LARGEST_FREE, SIZES};
pub use scenery::Solid;

/// Steps in a second, whatever the ticks of a game are.
pub const STEPS: u32 = 60;
/// Rows of one game that have a body.
pub const MAX_BODIES: usize = 16_384;
/// Those of them that move by themselves: free ones and characters.
pub const MAX_FREE: usize = 4_096;
/// Answers to questions in one tick.
pub const MAX_ANSWERS: usize = 1_024;
/// Records about touches in one tick.
pub const MAX_TOUCHES: usize = 4_096;
/// Bodies that all questions of a tick about a neighbourhood look at together.
const MAX_LOOKS: usize = 1 << 16;
/// Largest ball that a question can move or look into, in metres.
const LARGEST_BALL: f32 = 50.0;

/// Where solid scenery comes from. It is only asked if a game has bodies or questions.
pub type Scenery = Box<dyn FnOnce() -> Vec<Solid> + Send>;

/// The bodies of one game.
pub struct Physics {
    /// Until the first body.
    scenery: Option<Scenery>,
    threads: usize,
    world: Option<World>,
    /// One for each table, in the order of the description.
    tables: Vec<Shadow>,
    limits: Limits,
    /// Bodies that the game moves, with their way in this tick.
    under_way: Vec<Way>,
    /// What the next tick hears.
    inbox: Inbox,
    found: Vec<(f32, Owner)>,
    rows_found: Vec<RowOf>,
    notes: Vec<String>,
    took: Duration,
}

/// What we know about one table.
#[derive(Default)]
struct Shadow {
    order: Order,
    /// Its turns are angles.
    is_angle: bool,
    /// In this order: what each row says after the last steps.
    rows: Vec<Row>,
    bodies: Vec<Option<Made>>,
    /// Which kinds of mistakes the author knows already.
    told: u16,
    /// New values, for each column of [`WRITTEN`].
    changes: [(Vec<RowId>, Vec<u8>); 5],
}

/// The columns that the engine writes.
const WRITTEN: [Role; 5] = [Role::Position, Role::Rotation, Role::Velocity, Role::Spin, Role::Ground];

#[derive(Clone, Copy)]
struct Made {
    body: Body,
    kind: Kind,
}

struct Way {
    body: Body,
    from: Motion,
    to: Motion,
}

/// Counts what has a limit.
#[derive(Default)]
struct Limits {
    bodies: usize,
    free: usize,
    told_touches: bool,
    told_answers: bool,
}

/// How much there is, for measurements.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    pub bodies: usize,
    pub awake: usize,
    /// Solid parts of the scenery.
    pub scenery: usize,
    /// How long the last call to [`Physics::advance`] took, in microseconds.
    pub micros: u32,
}

fn moves_by_itself(kind: Kind) -> bool {
    matches!(kind, Kind::Free | Kind::Character)
}

impl Limits {
    fn add(&mut self, kind: Kind) -> Result<(), Fault> {
        if self.bodies >= MAX_BODIES || moves_by_itself(kind) && self.free >= MAX_FREE {
            return Err(Fault::TooMany);
        }
        self.bodies += 1;
        self.free += usize::from(moves_by_itself(kind));
        Ok(())
    }

    fn remove(&mut self, kind: Kind) {
        self.bodies -= 1;
        self.free -= usize::from(moves_by_itself(kind));
    }
}

impl Physics {
    /// `threads` is how many of them may work on a step. The results do not depend on it.
    pub fn new(scenery: Scenery, threads: usize) -> Physics {
        Physics {
            scenery: Some(scenery),
            threads,
            world: None,
            tables: Vec::new(),
            limits: Limits::default(),
            under_way: Vec::new(),
            inbox: Inbox::new(),
            found: Vec::new(),
            rows_found: Vec::new(),
            notes: Vec::new(),
            took: Duration::ZERO,
        }
    }

    /// Call it after every completed call of the game, also after the first one. Bodies follow the rows and then move on
    /// to the time of the next tick, and questions are answered.
    ///
    /// An error is a mistake of ours, never one of the game.
    pub fn advance(&mut self, tables: &Tables<'_>, tick: u64, commands: &[Command]) -> Result<(), GameError> {
        let began = Instant::now();
        let result = self.go_on(tables, tick, commands);
        self.took = began.elapsed();
        result
    }

    fn go_on(&mut self, tables: &Tables<'_>, tick: u64, commands: &[Command]) -> Result<(), GameError> {
        self.inbox.clear();
        let asks = commands.iter().any(|c| matches!(c, Command::Cast(_) | Command::Near(_)));
        if self.world.is_none() {
            let has_bodies = |table: Table<'_>| Columns::of(&table).is_some() && table.rows() > 0;
            if !asks && !tables.iter().any(has_bodies) {
                return Ok(());
            }
            let scenery = self.scenery.take().map(|make| make()).unwrap_or_default();
            self.world = Some(World::new(&scenery, self.threads));
        }
        let is_new = self.tables.is_empty();
        for (number, table) in tables.iter().enumerate() {
            if self.tables.len() <= number {
                self.tables.push(Shadow::default());
            }
            self.follow(number, &table)?;
        }
        let Some(world) = &mut self.world else { return Ok(()) };
        if is_new {
            // Characters look for the ground before the first step.
            world.settle();
        }

        // The rates need not fit: then some ticks have more steps than others, and all together the right number.
        let done = |tick: u64| tick * u64::from(STEPS) / u64::from(tables.ticks().max(1));
        let steps = done(tick + 1) - done(tick);
        for step in 1..=steps {
            let part = step as f32 / steps as f32;
            for Way { body, from, to } in &self.under_way {
                let (place, turn) = if step == steps {
                    (to.place, to.turn)
                } else {
                    (from.place.lerp(to.place, part), from.turn.slerp(to.turn, part))
                };
                world.carry(*body, place, turn);
            }
            world.step();
        }
        if steps > 0 {
            self.under_way.clear();
        }

        self.write_back(tables);
        self.tell_touches(tables);
        self.answer(tables, commands);
        Ok(())
    }

    /// Rewind a prediction world without rebuilding the static collision index.
    /// The replicated values already include the server's last physics step.
    pub fn reconcile(&mut self, tables: &Tables<'_>) -> Result<(), GameError> {
        self.inbox.clear();
        if self.world.is_none() {
            let scenery = self.scenery.take().map(|make| make()).unwrap_or_default();
            self.world = Some(World::new(&scenery, self.threads));
        }
        for (i, t) in tables.iter().enumerate() {
            if self.tables.len() <= i {
                self.tables.push(Shadow::default());
            }
            self.follow(i, &t)?;
        }
        if let Some(world) = &mut self.world {
            for way in self.under_way.drain(..) {
                world.put(way.body, way.to.place, way.to.turn);
            }
            for shadow in &self.tables {
                for (row, made) in shadow.rows.iter().zip(&shadow.bodies) {
                    if let Some(body) = made
                        && let Some(walker) = world.walker(body.body)
                    {
                        walker.rewind(row.ground != 0, row.velocity());
                    }
                }
            }
            world.settle();
        }
        Ok(())
    }

    /// What the next tick has to hear: the answers of the last call to [`Physics::advance`].
    pub fn inbox(&self) -> &Inbox {
        &self.inbox
    }

    /// The tables as they will be when the next tick begins: with the places where the bodies are now. For everybody who
    /// draws.
    pub fn newest<'a>(&'a self, tables: &Tables<'a>) -> Newest<'a> {
        Newest { tables: *tables, physics: self }
    }

    /// How much of a way is free for a ball, from 0 to 1. Only what does not move by itself is in its way, and neither
    /// is the row with this table and id. For cameras: nothing else may push them around.
    pub fn free_part(&self, tables: &Tables<'_>, start: Vec3, way: Vec3, radius: f32, past: (u32, RowId)) -> f32 {
        let length = way.length();
        let Some(world) = self.world.as_ref().filter(|_| start.is_finite() && length.is_finite() && length > 0.0)
        else {
            return 1.0;
        };
        let except = body_of(&self.tables, tables, past.0, past.1);
        world.cast(start, way, radius, WALLS, except).map_or(1.0, |struck| (struck.distance / length).min(1.0))
    }

    /// What the author of the game should know. Each kind of mistake is told once for each table.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    pub fn facts(&self) -> Facts {
        let world = self.world.as_ref();
        Facts {
            bodies: self.limits.bodies,
            awake: world.map_or(0, World::awake),
            scenery: world.map_or(0, |w| w.scenery),
            micros: self.took.as_micros() as u32,
        }
    }

    // ---- Inside ----

    /// Brings the bodies of one table to what its rows say.
    fn follow(&mut self, number: usize, table: &Table<'_>) -> Result<(), GameError> {
        let (Some(columns), Some(world)) = (Columns::of(table), &mut self.world) else { return Ok(()) };
        let shadow = &mut self.tables[number];
        let ids = table.ids();
        let is_angle = columns.turn_is_angle();
        shadow.is_angle = is_angle;
        for (place, id) in ids.iter().enumerate() {
            match shadow.order.bring(*id, place)? {
                Brought::Here => {}
                Brought::From(old) => {
                    shadow.rows.swap(place, old);
                    shadow.bodies.swap(place, old);
                }
                Brought::New => {
                    shadow.rows.push(Row::NEW);
                    shadow.bodies.push(None);
                    let last = shadow.rows.len() - 1;
                    shadow.rows.swap(place, last);
                    shadow.bodies.swap(place, last);
                }
            }
            let row = columns.read(place, &shadow.rows[place]);
            let old = std::mem::replace(&mut shadow.rows[place], row);
            if old == row {
                continue;
            }
            let made = &mut shadow.bodies[place];
            let result = match made {
                Some(made) if !row.is_made_differently(&old) => adjust(world, made, &row, &old, is_angle).map(|way| {
                    self.under_way.extend(way);
                }),
                _ => {
                    let owner = Owner { table: number as u32, row: *id };
                    remake(world, &mut self.limits, made, owner, row, &columns)
                }
            };
            if let Err(fault) = result {
                if let Some(old) = made.take() {
                    world.remove(old.body);
                    self.limits.remove(old.kind);
                }
                tell(&mut self.notes, &mut shadow.told, table, place, &row, fault);
            }
        }
        shadow.order.cut(ids.len());
        shadow.rows.truncate(ids.len());
        for gone in shadow.bodies.drain(ids.len()..).flatten() {
            world.remove(gone.body);
            self.limits.remove(gone.kind);
        }
        Ok(())
    }

    /// Writes down where the bodies are now, for the next tick.
    fn write_back(&mut self, tables: &Tables<'_>) {
        let (Some(world), shadows) = (&mut self.world, &mut self.tables) else { return };
        for shadow in shadows.iter_mut() {
            shadow.changes.iter_mut().for_each(|(ids, values)| {
                ids.clear();
                values.clear();
            });
        }
        let mut lost: Vec<(Owner, Fault)> = Vec::new();
        world.moved(|owner, motion, stands| {
            let Some(shadow) = shadows.get_mut(owner.table as usize) else { return };
            let Some(place) = shadow.order.place(owner.row) else { return };
            let Some(Made { kind, .. }) = shadow.bodies[place] else { return };
            // Characters come again with what the game shall see.
            if !moves_by_itself(kind) || (kind == Kind::Character) != stands.is_some() {
                return;
            }
            if !motion.place.abs().cmple(Vec3::splat(FAR)).all() {
                lost.push((owner, Fault::Place));
                return;
            }
            shadow.write(owner.row, place, motion, stands);
        });
        lost.extend(world.broken().map(|owner| (owner, Fault::Broken)));
        for (owner, fault) in lost {
            let Some(table) = tables.iter().nth(owner.table as usize) else { continue };
            let Some(shadow) = shadows.get_mut(owner.table as usize) else { continue };
            let Some(place) = shadow.order.place(owner.row) else { continue };
            if let Some(gone) = shadow.bodies[place].take() {
                world.remove(gone.body);
                self.limits.remove(gone.kind);
                let row = shadow.rows[place];
                tell(&mut self.notes, &mut shadow.told, &table, place, &row, fault);
            }
        }
        for (table, shadow) in tables.iter().zip(shadows) {
            for (role, (ids, values)) in WRITTEN.into_iter().zip(&shadow.changes) {
                if let Some(column) = table.with_role(role).filter(|_| !ids.is_empty()) {
                    self.inbox.changes(table.info.number, column.info.number, column.info.kind, ids, values);
                }
            }
        }
    }

    fn tell_touches(&mut self, tables: &Tables<'_>) {
        let (Some(world), shadows) = (&mut self.world, &self.tables) else { return };
        let (mut told, inbox) = (0, &mut self.inbox);
        world.take_touches(|touching| {
            let [a, b] = touching.sides;
            for (asks, other, normal) in [(a, b, touching.normal), (b, a, -touching.normal)] {
                let Some(asks) = asks else { continue };
                let Some(shadow) = shadows.get(asks.table as usize) else { continue };
                // It may be gone, or only the other side wants to know.
                if shadow.order.place(asks.row).is_none_or(|place| shadow.rows[place].touch == 0) {
                    continue;
                }
                told += 1;
                if told > MAX_TOUCHES {
                    continue;
                }
                inbox.touch(&Touch {
                    row: asks.row,
                    other: other.map_or(RowId::NONE, |o| o.row),
                    table: number_of(tables, Some(asks)),
                    other_table: number_of(tables, other),
                    begins: touching.begins.into(),
                    speed: touching.speed,
                    point: touching.point.into(),
                    // Not -0.
                    normal: (normal + Vec3::ZERO).into(),
                });
            }
        });
        if told > MAX_TOUCHES && !std::mem::replace(&mut self.limits.told_touches, true) {
            self.notes.push(format!("{told} touches in one tick are too many. A game hears about {MAX_TOUCHES}"));
        }
    }

    fn answer(&mut self, tables: &Tables<'_>, commands: &[Command]) {
        let Some(world) = &self.world else { return };
        let (mut answers, mut looks) = (0, MAX_LOOKS);
        let mut left_out = 0;
        for command in commands {
            if !matches!(command, Command::Cast(_) | Command::Near(_)) {
                continue;
            }
            answers += 1;
            if answers > MAX_ANSWERS {
                left_out += 1;
                continue;
            }
            match command {
                Command::Cast(cast) => {
                    let hit = hit(world, &self.tables, tables, cast);
                    self.inbox.hit(&hit);
                }
                Command::Near(near) => {
                    let Near { number, most, centre, radius } = *near;
                    self.found.clear();
                    let found = &mut self.found;
                    let radius = radius.min(LARGEST_BALL);
                    if !world.near(centre.into(), radius, &mut looks, |far, owner| found.push((far, owner))) {
                        left_out += 1;
                        continue;
                    }
                    // Whoever is equally far away comes in the order of its table.
                    found.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                    found.truncate(most.min(MOST_FOUND) as usize);
                    self.rows_found.clear();
                    self.rows_found.extend(found.iter().map(|(_, owner)| RowOf {
                        row: owner.row,
                        table: number_of(tables, Some(*owner)),
                        reserved: 0,
                    }));
                    self.inbox.found(number, &self.rows_found);
                }
                _ => {}
            }
        }
        if left_out > 0 && !std::mem::replace(&mut self.limits.told_answers, true) {
            self.notes.push(format!("{left_out} questions of one tick were too many and got no answer"));
        }
    }
}

/// The permanent number of a table. 0 for no row.
fn number_of(tables: &Tables<'_>, owner: Option<Owner>) -> u32 {
    owner.and_then(|o| tables.iter().nth(o.table as usize)).map_or(0, |table| table.info.number)
}

/// The body of a row, if it has one. Tables have permanent numbers.
fn body_of(shadows: &[Shadow], tables: &Tables<'_>, table: u32, row: RowId) -> Option<Body> {
    let shadow = shadows.get(tables.iter().position(|t| t.info.number == table)?)?;
    Some(shadow.bodies[shadow.order.place(row)?]?.body)
}

fn hit(world: &World, shadows: &[Shadow], tables: &Tables<'_>, cast: &Cast) -> Hit {
    let except = body_of(shadows, tables, cast.except_table, cast.except);
    // Nothing is further away than the world is wide.
    let way = Vec3::from(cast.way).clamp(Vec3::splat(-4.0 * FAR), Vec3::splat(4.0 * FAR));
    let start = Vec3::from(cast.start).clamp(Vec3::splat(-2.0 * FAR), Vec3::splat(2.0 * FAR));
    let nothing = Hit { number: cast.number, ..Hit::default() };
    match world.cast(start, way, cast.radius.min(LARGEST_BALL), SOLID, except) {
        None => nothing,
        Some(struck) => Hit {
            row: struck.owner.map_or(RowId::NONE, |o| o.row),
            table: number_of(tables, struck.owner),
            hit: 1,
            distance: struck.distance,
            point: struck.point.into(),
            normal: struck.normal.into(),
            ..nothing
        },
    }
}

/// Takes over what has changed in a row whose body stays the same.
fn adjust(
    world: &mut World,
    made: &Made,
    row: &Row,
    old: &Row,
    is_angle: bool,
) -> Result<impl Iterator<Item = Way> + use<>, Fault> {
    let Made { body, kind } = *made;
    let mut way = None;
    if (row.place, row.turn) != (old.place, old.turn) {
        let to = row.motion(is_angle)?;
        if kind == Kind::Moved && row.jump == old.jump {
            way = world.motion(body).map(|from| Way { body, from, to });
        } else {
            world.put(body, to.place, to.turn);
        }
    }
    if moves_by_itself(kind) {
        if row.velocity != old.velocity {
            world.set_velocity(body, row.velocity());
            // Only another speed upwards is a jump. One that changes its direction stays on the ground.
            if row.velocity[1] != old.velocity[1]
                && let Some(walker) = world.walker(body)
            {
                walker.jumps = row.velocity().y > 0.0;
            }
        }
        if row.spin != old.spin {
            world.set_spin(body, row.spin());
        }
    }
    let stuff = row.stuff(kind)?;
    if old.stuff(kind) != Ok(stuff) {
        world.set_stuff(body, stuff);
    }
    if let Some(walker) = world.walker(body) {
        walker.walk = vec3(row.walk);
    }
    Ok(way.into_iter())
}

/// Makes a new body for a row, or none if it wants none.
fn remake(
    world: &mut World,
    limits: &mut Limits,
    made: &mut Option<Made>,
    owner: Owner,
    row: Row,
    columns: &Columns<'_>,
) -> Result<(), Fault> {
    let mut old_motion = None;
    if let Some(old) = made.take() {
        old_motion = world.motion(old.body);
        world.remove(old.body);
        limits.remove(old.kind);
    }
    let Some(kind) = row.kind()? else { return Ok(()) };
    let (form, mut motion, stuff) = (row.form(kind)?, row.motion(columns.turn_is_angle())?, row.stuff(kind)?);
    // Without columns for them, speeds are only known here.
    if let Some(old) = old_motion {
        motion.velocity = if columns.velocity.is_some() { motion.velocity } else { old.velocity };
        motion.spin = if columns.spin.is_some() { motion.spin } else { old.spin };
    }
    limits.add(kind)?;
    let body = world.add(owner, kind, form, columns.turns(), motion, stuff);
    if let Some(walker) = world.walker(body) {
        walker.walk = vec3(row.walk);
        walker.jumps = motion.velocity.y > 0.0;
    }
    *made = Some(Made { body, kind });
    Ok(())
}

fn tell(notes: &mut Vec<String>, told: &mut u16, table: &Table<'_>, place: usize, row: &Row, fault: Fault) {
    if *told & fault as u16 == 0 {
        *told |= fault as u16;
        let what = match fault {
            Fault::TooMany => format!(
                "there are too many bodies. A game can have {MAX_BODIES}, and {MAX_FREE} of them can be free or \
                 characters"
            ),
            _ => row.explain(fault),
        };
        notes.push(format!("table {}, row {place}: {what}. Rows like this have no body", table.info.name));
    }
}

impl Shadow {
    /// The engine has moved this row.
    fn write(&mut self, id: RowId, place: usize, motion: &Motion, stands: Option<bool>) {
        let row = &mut self.rows[place];
        let old = *row;
        let bits = |v: Vec3| v.to_array().map(f32::to_bits);
        row.place = bits(motion.place);
        row.velocity = bits(motion.velocity);
        if let Some(stands) = stands {
            row.ground = stands.into();
        } else {
            row.spin = bits(motion.spin);
            row.turn = if self.is_angle {
                let angle = 2.0 * motion.turn.y.atan2(motion.turn.w);
                // Not every turn comes back exactly as the same angle.
                let same = Quat::from_rotation_y(f32::from_bits(old.turn[0])).dot(motion.turn).abs() > 1.0 - 1e-7;
                if same { old.turn } else { [angle.to_bits(), 0, 0, 0] }
            } else {
                motion.turn.to_array().map(f32::to_bits)
            };
        }
        let new = *row;
        let changed = [
            old.place != new.place,
            old.turn != new.turn,
            old.velocity != new.velocity,
            old.spin != new.spin,
            old.ground != new.ground,
        ];
        let turn = if self.is_angle { 4 } else { 16 };
        let values: [&[u8]; 5] = [
            bytes(&new.place, 12),
            bytes(&new.turn, turn),
            bytes(&new.velocity, 12),
            bytes(&new.spin, 12),
            bytes(&new.ground, 1),
        ];
        for (((ids, all), value), _) in self.changes.iter_mut().zip(values).zip(changed).filter(|(_, changed)| *changed)
        {
            ids.push(id);
            all.extend_from_slice(value);
        }
    }
}

/// See [`Physics::newest`].
pub struct Newest<'a> {
    tables: Tables<'a>,
    physics: &'a Physics,
}

impl Newest<'_> {
    pub fn look<R>(&self, work: impl FnOnce(&Tables<'_>) -> R) -> R {
        work(&self.tables.seen_through(self))
    }
}

impl Source for Newest<'_> {
    fn ids(&self, table: usize) -> &[RowId] {
        self.tables.ids(table)
    }

    fn values(&self, table: usize, column: usize) -> Values<'_> {
        let newer = || {
            let shadow = self.physics.tables.get(table).filter(|s| !s.rows.is_empty())?;
            let info = self.tables.iter().nth(table)?.info.columns.get(column)?;
            rows::column(&shadow.rows, info.role?, usize::from(info.size))
        };
        newer().unwrap_or_else(|| self.tables.values(table, column))
    }
}
