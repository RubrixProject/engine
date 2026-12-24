//! Shows a game: rows of its tables that have a place and a look become objects of a scene, and rows with words become
//! lines on top of it. What the columns mean is
//! written in `contracts/docs/game-interface.md`, "Rows that can be seen".
//!
//! Rows are recognised by their id. A row that did not change costs one comparison, and nothing on the card. Games are
//! not trusted: a row that makes no sense is not shown, its author gets a note, and everything else goes on.

mod figure;
mod lines;
mod looks;

use assets::Srgb;
use game_interface::RowId;
use game_interface::description::{Kind, Role};
use glam::{Quat, Vec3};
use renderer::{Error, Move, Object, ObjectId, Overlay, Placement, Position, Scene};
use runtime::{Brought, Order, Table, Tables, Values};

pub use looks::Looks;

/// So many rows of one game are looked at. The last ones are missing if there are more.
pub const MAX_ROWS: usize = 1 << 17;

/// The rows of one game in a scene. Other objects of the scene are left alone.
pub struct Stage {
    looks: Looks,
    /// One for each table, in the order of the description.
    tables: Vec<Shown>,
    moves: Vec<Move>,
    /// A row that nobody shall see, with the number of its table.
    hidden: Option<(u32, RowId)>,
    lines: lines::Lines,
    notes: Vec<String>,
    told_too_many: bool,
    told_nothing: bool,
}

/// What is shown of one table.
#[derive(Default)]
struct Shown {
    order: Order,
    /// In this order.
    rows: Vec<Row>,
    /// Which kinds of mistakes the author knows already.
    told: u8,
}

struct Row {
    /// What the game wrote.
    values: RowValues,
    /// Where the object is, or where it is on its way to.
    placement: Placement,
    /// `None` if there is nothing to be seen.
    object: Option<ObjectId>,
    figure: Option<Box<figure::Figure>>,
}

/// Everything about one row that can be seen, as bits, so that comparing is cheap and exact.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct RowValues {
    look: u64,
    jump: u64,
    place: [u32; 3],
    /// Four numbers, or one angle.
    turn: [u32; 4],
    /// Three numbers, or one for all directions.
    scale: [u32; 3],
    colour: u32,
}

/// Why a row cannot be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Fault {
    Look = 1,
    Turn = 2,
    Scale = 4,
    Place = 8,
}

/// The columns that matter.
struct Columns<'a> {
    place: Values<'a>,
    look: Values<'a>,
    turn: Option<Values<'a>>,
    turn_is_angle: bool,
    scale: Option<Values<'a>>,
    one_scale: bool,
    colour: Option<Values<'a>>,
    jump: Option<Values<'a>>,
    body: Option<Values<'a>>,
    ground: Option<Values<'a>>,
    velocity: Option<Values<'a>>,
    dt: f32,
    /// Nobody shall see this row.
    hidden: Option<usize>,
}

impl<'a> Columns<'a> {
    /// `None` if nobody can see the rows of this table.
    fn of(table: &Table<'a>) -> Option<Columns<'a>> {
        let values = |role| table.with_role(role).map(|c| c.values);
        let is = |role, kind| table.with_role(role).is_some_and(|c| c.info.kind == kind);
        Some(Columns {
            place: values(Role::Position)?,
            look: values(Role::Look)?,
            turn: values(Role::Rotation),
            turn_is_angle: is(Role::Rotation, Kind::F32),
            scale: values(Role::Scale),
            one_scale: is(Role::Scale, Kind::F32),
            colour: values(Role::Colour),
            jump: values(Role::Jump),
            body: values(Role::Body),
            ground: values(Role::Ground),
            velocity: values(Role::Velocity),
            dt: 1. / 60.,
            hidden: None,
        })
    }

    #[inline]
    fn read(&self, row: usize) -> RowValues {
        const ONE: u32 = 1f32.to_bits();
        let one = |values: &Values<'_>| number::<u32>(values, row);
        RowValues {
            look: if self.hidden == Some(row) { 0 } else { number(&self.look, row) },
            jump: self.jump.as_ref().map_or(0, |v| counter(v.get(row))),
            place: number(&self.place, row),
            turn: match &self.turn {
                None => [0, 0, 0, ONE],
                Some(v) if self.turn_is_angle => [one(v), 0, 0, 0],
                Some(v) => number(v, row),
            },
            scale: match &self.scale {
                None => [ONE; 3],
                Some(v) if self.one_scale => [one(v); 3],
                Some(v) => number(v, row),
            },
            // The highest byte has no meaning.
            colour: self.colour.as_ref().map_or(0xFF_FF_FF, |v| one(v) & 0xFF_FF_FF),
        }
    }
}

/// One value of a column whose kind has exactly this size. The runtime has checked the sizes, so zero is never used.
#[inline]
fn number<T: bytemuck::AnyBitPattern>(values: &Values<'_>, row: usize) -> T {
    values.get(row).and_then(|b| bytemuck::try_pod_read_unaligned(b).ok()).unwrap_or(T::zeroed())
}

/// An unsigned number of any size.
fn counter(bytes: Option<&[u8]>) -> u64 {
    let mut all = [0; 8];
    if let Some(bytes) = bytes
        && let Some(low) = all.get_mut(..bytes.len())
    {
        low.copy_from_slice(bytes);
    }
    u64::from_le_bytes(all)
}

impl RowValues {
    fn placement(&self, columns: &Columns<'_>) -> Result<Placement, Fault> {
        let position = Position::near(Vec3::from(self.place.map(f32::from_bits))).ok_or(Fault::Place)?;
        let turn = self.turn.map(f32::from_bits);
        let rotation = if columns.turn_is_angle {
            if !turn[0].is_finite() {
                return Err(Fault::Turn);
            }
            Quat::from_rotation_y(turn[0])
        } else {
            // Long rotations would overflow, and nobody needs them.
            let length = Quat::from_array(turn).length();
            if !(1e-3..=1e3).contains(&length) {
                return Err(Fault::Turn);
            }
            Quat::from_array(turn) / length
        };
        let placement = Placement { position, rotation, scale: Vec3::from(self.scale.map(f32::from_bits)) };
        if placement.is_possible() { Ok(placement) } else { Err(Fault::Scale) }
    }

    /// What this row looks like, or `None` if it wants to be invisible.
    fn object(&self, columns: &Columns<'_>, looks: &Looks) -> Result<Option<Object>, Fault> {
        if self.look == 0 {
            return Ok(None);
        }
        let look = looks.get(self.look).ok_or(Fault::Look)?;
        let placement = self.placement(columns)?;
        let colour = Srgb::hex(self.colour);
        // Rows of games change often, so all of them count as moving.
        Ok(Some(Object { placement, mesh: look.mesh, material: look.material, colour, moving: true }))
    }
}

impl Stage {
    /// For a new game, whose tables nobody has seen yet.
    pub fn new(looks: Looks) -> Stage {
        let (tables, moves, hidden, lines, notes) = Default::default();
        Stage { looks, tables, moves, hidden, lines, notes, told_too_many: false, told_nothing: false }
    }

    /// From the next update on, this row cannot be seen, whatever its look says. It is given with the number of its
    /// table. For the figure through whose eyes somebody looks.
    pub fn hide(&mut self, row: Option<(u32, RowId)>) {
        self.hidden = row;
    }

    /// Brings the scene to the state of the game. Rows that moved are then on their way from where they were at the last
    /// call, see [`Scene::blend`].
    ///
    /// Call it after a tick, and not more often. If several ticks come before the next frame, everything moves over all
    /// of them at once.
    ///
    /// An error is a mistake of ours, never one of the game.
    pub fn update(&mut self, tables: &Tables<'_>, scene: &mut Scene) -> Result<(), Error> {
        self.moves.clear();
        let mut room = MAX_ROWS;
        let mut wanted = 0;
        let mut can_be_seen = false;
        for (number, table) in tables.iter().enumerate() {
            if self.tables.len() <= number {
                self.tables.push(Shown::default());
            }
            let Some(mut columns) = Columns::of(&table) else { continue };
            can_be_seen = true;
            columns.dt = 1. / tables.ticks().max(1) as f32;
            let ids = table.ids();
            if let Some((_, hidden)) = self.hidden.filter(|(number, _)| *number == table.info.number) {
                columns.hidden = ids.iter().position(|id| *id == hidden);
            }
            wanted += ids.len();
            let ids = &ids[..ids.len().min(room)];
            room -= ids.len();
            let (shown, looks, moves) = (&mut self.tables[number], &self.looks, &mut self.moves);
            shown.update(ids, &columns, looks, scene, moves, |fault, row, values| {
                let note = format!("table {}, row {row}: {}", table.info.name, explain(fault, values, &columns));
                self.notes.push(note);
            })?;
        }
        if wanted > MAX_ROWS && !std::mem::replace(&mut self.told_too_many, true) {
            self.notes.push(format!("the game has {wanted} rows to show, and only the first {MAX_ROWS} are shown"));
        }
        if !can_be_seen && !std::mem::replace(&mut self.told_nothing, true) {
            self.notes.push("no table has columns marked as position and as look, so there is nothing to see".into());
        }
        scene.set_moves(&self.moves)
    }

    /// Brings the words of a game to the state of the game, as far as this player should read them. Belongs after every
    /// [`Stage::update`].
    pub fn words(&mut self, tables: &Tables<'_>, player: u32, overlay: &mut Overlay) -> Result<(), Error> {
        self.lines.update(tables, player, overlay, &mut self.notes)
    }

    /// What the author of the game should know. Each kind of mistake is told once for each table.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// How many rows can be seen, if somebody looks.
    pub fn shown(&self) -> usize {
        self.tables.iter().flat_map(|t| &t.rows).filter(|r| r.object.is_some() || r.figure.is_some()).count()
    }
}

/// How far the rows of a game reach from the middle, in metres, to the sides and to the front and back. For tools that
/// look for a place for a camera. Never more than 10 km.
pub fn reach(tables: &Tables<'_>) -> f32 {
    let mut far = 0.0f32;
    for table in tables.iter() {
        let Some(columns) = Columns::of(&table) else { continue };
        for row in (0..table.rows().min(MAX_ROWS)).filter(|row| number::<u64>(&columns.look, *row) != 0) {
            let [x, _, z]: [f32; 3] = number(&columns.place, row);
            far = far.max(x.abs()).max(z.abs());
        }
    }
    far.min(10_000.0)
}

impl Shown {
    fn update(
        &mut self,
        ids: &[RowId],
        columns: &Columns<'_>,
        looks: &Looks,
        scene: &mut Scene,
        moves: &mut Vec<Move>,
        mut tell: impl FnMut(Fault, usize, &RowValues),
    ) -> Result<(), Error> {
        for (place, id) in ids.iter().enumerate() {
            let values = columns.read(place);
            let is_new = match self.order.bring(*id, place).map_err(|e| Error::Refused(e.message))? {
                Brought::Here => false,
                Brought::From(old) => {
                    self.rows.swap(place, old);
                    false
                }
                Brought::New => {
                    let nothing = RowValues { look: 0, jump: 0, place: [0; 3], turn: [0; 4], scale: [0; 3], colour: 0 };
                    let placement = Placement::at(Position::ORIGIN);
                    self.rows.push(Row { values: nothing, placement, object: None, figure: None });
                    let last = self.rows.len() - 1;
                    self.rows.swap(place, last);
                    true
                }
            };
            let row = &mut self.rows[place];
            // Large crowds without a controller use the single-mesh level.
            // Cap the number of articulated objects even for an untrusted table.
            if values.look == game_interface::looks::FIGURE
                && place < 256
                && columns
                    .body
                    .as_ref()
                    .is_some_and(|body| number::<u8>(body, place) == game_interface::bodies::CHARACTER)
                && let Ok(root) = values.placement(columns)
            {
                if let Some(id) = row.object.take() {
                    scene.remove(id)?;
                }
                let motion = figure::Motion {
                    root,
                    colour: Srgb::hex(values.colour),
                    dt: columns.dt,
                    grounded: columns.ground.as_ref().is_none_or(|v| number::<u8>(v, place) != 0),
                    vertical: columns.velocity.as_ref().map_or(0., |v| number::<[f32; 3]>(v, place)[1]),
                    jump: row.values.jump != values.jump,
                };
                row.figure.get_or_insert_with(Default::default).update(motion, &looks.figure, scene, moves)?;
                row.values = values;
                continue;
            }
            if let Some(mut figure) = row.figure.take() {
                figure.remove(scene)?;
            } else if !is_new && row.values == values {
                continue;
            }
            let old = std::mem::replace(&mut row.values, values);
            let wanted = values.object(columns, looks);
            let fault = match (row.object, wanted) {
                (None, Ok(Some(object))) => {
                    row.placement = object.placement;
                    scene.add(&object).map(|id| row.object = Some(id)).err().map(|_| Fault::Place)
                }
                (None, Ok(None)) => None,
                (None, Err(fault)) => Some(fault),
                (Some(id), Ok(Some(object))) => {
                    let from = std::mem::replace(&mut row.placement, object.placement);
                    let jumped = old.jump != values.jump;
                    // The card keeps everything but the place, so a row that only moves is not sent again.
                    let same = (old.look, old.colour) == (values.look, values.colour);
                    if (jumped || !same) && scene.change(id, &object).is_err() {
                        scene.remove(id)?;
                        row.object = None;
                        Some(Fault::Place)
                    } else {
                        if !jumped && from != object.placement {
                            moves.push(Move { object: id, from, to: object.placement });
                        }
                        None
                    }
                }
                (Some(id), hidden) => {
                    scene.remove(id)?;
                    row.object = None;
                    hidden.err()
                }
            };
            if let Some(fault) = fault
                && self.told & fault as u8 == 0
            {
                self.told |= fault as u8;
                tell(fault, place, &values);
            }
        }
        self.order.cut(ids.len());
        for mut gone in self.rows.drain(ids.len()..) {
            if let Some(figure) = &mut gone.figure {
                figure.remove(scene)?;
            }
            if let Some(id) = gone.object {
                scene.remove(id)?;
            }
        }
        Ok(())
    }
}

/// Words for the author of a game.
fn explain(fault: Fault, values: &RowValues, columns: &Columns<'_>) -> String {
    let number = |v: f32| if v == 0.0 || (1e-3..1e6).contains(&v.abs()) { format!("{v}") } else { format!("{v:e}") };
    let numbers = |all: &[u32]| {
        let all: Vec<String> = all.iter().map(|v| number(f32::from_bits(*v))).collect();
        all.join(", ")
    };
    let what = match fault {
        Fault::Look => format!("there is no look with the number {}", values.look),
        Fault::Turn if columns.turn_is_angle => format!("the angle {} is no angle", numbers(&values.turn[..1])),
        Fault::Turn => format!("the rotation ({}) has no direction", numbers(&values.turn)),
        Fault::Scale => {
            let scale = &values.scale[..if columns.one_scale { 1 } else { 3 }];
            format!(
                "the scale ({}) is not a size. It must be greater than zero, and not absurdly large",
                numbers(scale)
            )
        }
        Fault::Place => format!("the place ({}) lies outside of the world", numbers(&values.place)),
    };
    format!("{what}. Rows like this are not shown")
}
