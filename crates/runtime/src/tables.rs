//! Tables as the engine sees them, wherever they are stored.

use crate::GameError;
use bytemuck::Pod;
use game_interface::{
    RowId,
    description::{self, Description, Kind, Role},
};
use std::collections::HashMap;

/// Where tables come from: the memory of a module, or a game inside the same program.
///
/// Tables and columns are numbered as in the description. Everything has as many rows as `ids`.
pub trait Source {
    fn ids(&self, table: usize) -> &[RowId];
    fn values(&self, table: usize, column: usize) -> Values<'_>;
}

/// The values of one column, one every `stride` bytes.
#[derive(Clone, Copy, Debug)]
pub struct Values<'a> {
    bytes: &'a [u8],
    size: usize,
    stride: usize,
}

impl<'a> Values<'a> {
    /// `bytes` begins with the first value and ends with the last one.
    pub fn new(bytes: &'a [u8], size: usize, stride: usize) -> Values<'a> {
        Values { bytes, size, stride: stride.max(1) }
    }
    /// The bytes of one value.
    #[inline]
    pub fn get(&self, row: usize) -> Option<&'a [u8]> {
        let first = row.checked_mul(self.stride)?;
        self.bytes.get(first..first.checked_add(self.size)?)
    }
    /// The bytes of each value.
    pub fn iter(&self) -> impl Iterator<Item = &'a [u8]> + use<'a> {
        let size = self.size;
        // The last value has no gap after it, so it is a shorter chunk.
        self.bytes.chunks(self.stride).map(move |c| &c[..size])
    }
    /// All bytes, if the values follow each other without gaps.
    pub fn dense(&self) -> Option<&'a [u8]> {
        (self.stride == self.size).then_some(self.bytes)
    }
}

/// All tables of a game at one moment.
#[derive(Clone, Copy)]
pub struct Tables<'a> {
    description: &'a Description,
    source: &'a dyn Source,
}

impl<'a> Tables<'a> {
    pub fn new(description: &'a Description, source: &'a dyn Source) -> Tables<'a> {
        Tables { description, source }
    }
    /// The same game with values from somewhere else.
    pub fn seen_through<'b>(&self, source: &'b dyn Source) -> Tables<'b>
    where
        'a: 'b,
    {
        Tables { description: self.description, source }
    }
    pub fn iter(&self) -> impl Iterator<Item = Table<'a>> + use<'a> {
        let source = self.source;
        self.description.tables.iter().enumerate().map(move |(index, info)| Table { index, info, source })
    }
    /// How often per second the game wants to be called.
    pub fn ticks(&self) -> u32 {
        self.description.ticks
    }
    /// A table by its name.
    pub fn get(&self, name: &str) -> Option<Table<'a>> {
        self.iter().find(|t| t.info.name == name)
    }
    /// A number for the whole content. Equal numbers mean equal tables.
    pub fn digest(&self) -> [u8; 32] {
        let mut hash = blake3::Hasher::new();
        for table in self.iter() {
            let ids = table.ids();
            hash.update(&(ids.len() as u64).to_le_bytes()).update(bytemuck::cast_slice(ids));
            for column in table.columns() {
                match column.values.dense() {
                    Some(all) => {
                        hash.update(all);
                    }
                    None => column.values.iter().for_each(|v| {
                        hash.update(v);
                    }),
                }
            }
        }
        hash.finalize().into()
    }
}

/// The same tables again, so that somebody can stand in front of them and replace some values.
impl Source for Tables<'_> {
    fn ids(&self, table: usize) -> &[RowId] {
        self.source.ids(table)
    }
    fn values(&self, table: usize, column: usize) -> Values<'_> {
        self.source.values(table, column)
    }
}

/// One table.
#[derive(Clone, Copy)]
pub struct Table<'a> {
    index: usize,
    pub info: &'a description::Table,
    source: &'a dyn Source,
}

impl<'a> Table<'a> {
    pub fn ids(&self) -> &'a [RowId] {
        self.source.ids(self.index)
    }
    pub fn rows(&self) -> usize {
        self.ids().len()
    }
    pub fn columns(&self) -> impl Iterator<Item = Column<'a>> + use<'a> {
        let (table, source) = (self.index, self.source);
        self.info.columns.iter().enumerate().map(move |(i, info)| Column { info, values: source.values(table, i) })
    }
    /// A column by its name.
    pub fn column(&self, name: &str) -> Option<Column<'a>> {
        self.columns().find(|c| c.info.name == name)
    }
    /// The column that has this role, if there is one.
    pub fn with_role(&self, role: Role) -> Option<Column<'a>> {
        let place = self.info.with_role(role)?;
        Some(Column { info: self.info.columns.get(place)?, values: self.source.values(self.index, place) })
    }
}

/// One column of a table.
#[derive(Clone, Copy)]
pub struct Column<'a> {
    pub info: &'a description::Column,
    pub values: Values<'a>,
}

impl<'a> Column<'a> {
    /// All values as numbers or records of type `T`. `None` if `T` has another size.
    pub fn read<T: Pod>(&self) -> Option<impl Iterator<Item = T> + use<'a, T>> {
        (size_of::<T>() == usize::from(self.info.size)).then(|| self.values.iter().map(bytemuck::pod_read_unaligned))
    }
    /// All values in one slice. `None` if they have gaps or `T` does not fit.
    pub fn slice<T: Pod>(&self) -> Option<&'a [T]> {
        (size_of::<T>() == usize::from(self.info.size)).then(|| bytemuck::try_cast_slice(self.values.dense()?).ok())?
    }
}

/// The rows of one table in the order of the last look, for those who keep something of their own for every row in a list
/// of the same order. Rows may change their places between two looks, and a row is recognised by its id.
#[derive(Default)]
pub struct Order {
    ids: Vec<RowId>,
    /// Where each id is. Only needed when rows change their places.
    places: HashMap<RowId, usize>,
}

/// What [`Order::bring`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brought {
    /// It was here already.
    Here,
    /// It was at this place. Swap the two in the list.
    From(usize),
    /// Nobody knows it. Put a new entry at the end of the list, then swap it with this place.
    New,
}

impl Order {
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
    /// Where the row with this id is.
    pub fn place(&self, id: RowId) -> Option<usize> {
        self.places.get(&id).copied()
    }
    /// The row with this id is now at this place. Go through all rows of a table from the first to the last, and end
    /// with [`Order::cut`]. Fails if the same id comes twice, which the runtime does not let through.
    #[inline]
    pub fn bring(&mut self, id: RowId, place: usize) -> Result<Brought, GameError> {
        if self.ids.get(place) == Some(&id) {
            return Ok(Brought::Here);
        }
        self.look_for(id, place)
    }
    fn look_for(&mut self, id: RowId, place: usize) -> Result<Brought, GameError> {
        let old = self.place(id);
        let from = old.unwrap_or(self.ids.len());
        if from < place || place > self.ids.len() {
            return Err(GameError::output(format!("the row {:#x} is in its table twice", id.0)));
        }
        if old.is_none() {
            self.ids.push(id);
        }
        // Whoever was here takes the other place. It is found later, or it is gone.
        self.ids.swap(place, from);
        for place in [from, place] {
            self.places.insert(self.ids[place], place);
        }
        Ok(old.map_or(Brought::New, Brought::From))
    }
    /// The table has only so many rows. Everything behind them in the list is gone.
    pub fn cut(&mut self, rows: usize) {
        for id in self.ids.drain(rows.min(self.ids.len())..) {
            self.places.remove(&id);
        }
    }
}

/// Checks everything the engine relies on: row ids, and the values of kinds with rules.
///
/// `seen` is working space that is kept between calls. `limit` is the highest number of rows.
pub fn check_values(tables: &Tables<'_>, limit: usize, seen: &mut Seen) -> Result<(), GameError> {
    for table in tables.iter() {
        let name = &table.info.name;
        let round = seen.next_round();
        for (row, id) in table.ids().iter().enumerate() {
            let slot = id.slot() as usize;
            if id.is_none() || slot >= limit {
                return Err(GameError::output(format!("table {name}, row {row}: the row id {:#x} is not valid", id.0)));
            }
            if slot >= seen.slots.len() {
                seen.slots.resize((slot + 1).next_power_of_two(), 0);
            }
            if seen.slots[slot] == round {
                return Err(GameError::output(format!(
                    "table {name}, row {row}: another row has the same id slot {slot}"
                )));
            }
            seen.slots[slot] = round;
        }
        for column in table.columns() {
            if let Some((row, cause)) = bad_value(&column) {
                return Err(GameError::output(format!("table {name}, field {}, row {row}: {cause}", column.info.name)));
            }
        }
    }
    Ok(())
}

/// Which slots were seen in the current table. Each check uses a new number, so nothing has to
/// be emptied.
#[derive(Default)]
#[doc(hidden)]
pub struct Seen {
    slots: Vec<u32>,
    round: u32,
}

impl Seen {
    fn next_round(&mut self) -> u32 {
        if self.round == u32::MAX {
            *self = Seen::default();
        }
        self.round += 1;
        self.round
    }
}

/// The first row with a value that breaks a rule, and what is wrong with it.
fn bad_value(column: &Column<'_>) -> Option<(usize, String)> {
    let first = |bad: fn(&[u8]) -> bool| column.values.iter().position(bad);
    match column.info.kind {
        Kind::Vec2 | Kind::Vec3 | Kind::Quat => {
            // Looking at everything without stopping early lets the compiler use SIMD.
            if let Some(numbers) = column.values.dense().and_then(|b| bytemuck::try_cast_slice::<u8, f32>(b).ok())
                && numbers.iter().fold(0, |bad, v| bad | u32::from(!v.is_finite())) == 0
            {
                return None;
            }
            let numbers = |v: &[u8]| -> [f32; 4] {
                let mut n = [0.0; 4];
                bytemuck::bytes_of_mut(&mut n)[..v.len()].copy_from_slice(v);
                n
            };
            let row = column.values.iter().position(|v| numbers(v).iter().any(|n| !n.is_finite()))?;
            let value = numbers(column.values.iter().nth(row)?);
            Some((row, format!("{:?} is not finite", &value[..usize::from(column.info.size) / 4])))
        }
        Kind::Bool => first(|v| v[0] > 1).map(|row| (row, "a bool must be 0 or 1".into())),
        Kind::Text => first(|v| {
            let end = v.iter().position(|b| *b == 0).unwrap_or(v.len());
            std::str::from_utf8(&v[..end]).is_err() || v[end..].iter().any(|b| *b != 0)
        })
        .map(|row| (row, "the text is not valid UTF-8 filled up with zeros".into())),
        _ => None, // every pattern of bits is a valid number
    }
}
