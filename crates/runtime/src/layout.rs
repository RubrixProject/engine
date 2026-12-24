//! Finds the tables of a game inside its memory, and refuses every address that is not right.

use crate::{
    GameError, Limits,
    tables::{Source, Values},
};
use bytemuck::Pod;
use game_interface::{
    RowId,
    command::MAX_LIST,
    description::Description,
    live::{LiveColumn, LiveTable, Outbox},
};
use std::ops::Range;

/// Where everything was after the last call. Only valid for the memory it was read from.
#[derive(Default)]
pub struct Layout {
    tables: Vec<Spot>,
    columns: Vec<Spot>,
    /// Index of the first column of each table.
    first_column: Vec<usize>,
    pub generations: Vec<u32>,
    pub commands: Range<usize>,
    /// Working space: everything the game writes, as (start, end, stride, size, what).
    areas: Vec<Area>,
}

#[derive(Clone, Copy)]
struct Spot {
    /// The first value up to and including the last one.
    start: usize,
    end: usize,
    size: usize,
    stride: usize,
}

#[derive(Clone, Copy)]
struct Area {
    spot: Spot,
    table: usize,
    column: Option<usize>,
}

impl Layout {
    /// Reads and checks everything the game says about places. `memory` must not change while the
    /// result is in use.
    pub fn read(
        &mut self,
        description: &Description,
        memory: &[u8],
        outbox: u32,
        limits: &Limits,
    ) -> Result<(), GameError> {
        self.tables.clear();
        self.columns.clear();
        self.first_column.clear();
        self.generations.clear();
        self.areas.clear();
        let bad = |what: String| GameError::output(what);
        let outbox: Outbox = one(memory, outbox).ok_or_else(|| {
            bad(format!("the outbox at {outbox:#x} is outside the memory of the game or not aligned"))
        })?;
        if outbox.table_count as usize != description.tables.len() {
            return Err(bad(format!(
                "the game describes {} tables but shows {}",
                description.tables.len(),
                outbox.table_count
            )));
        }
        for (t, table) in description.tables.iter().enumerate() {
            let name = &table.name;
            let live: LiveTable = item(memory, outbox.tables, t)
                .ok_or_else(|| bad(format!("table {name}: its entry is outside the memory of the game")))?;
            if live.column_count as usize != table.columns.len() {
                return Err(bad(format!(
                    "table {name}: has {} fields but shows {}",
                    table.columns.len(),
                    live.column_count
                )));
            }
            if live.rows as usize > limits.rows {
                return Err(bad(format!(
                    "table {name}: {} rows are more than the limit of {}",
                    live.rows, limits.rows
                )));
            }
            // Texts are only put together when something is wrong, because this runs every tick.
            let place = |address, size, stride, align, what: &dyn std::fmt::Display| {
                spot(memory.len(), address, live.rows, size, stride, align)
                    .map_err(|cause| bad(format!("table {name}, {what}: {cause}")))
            };
            let ids = place(live.ids, size_of::<RowId>() as u32, size_of::<RowId>() as u32, 8, &"row ids")?;
            self.tables.push(ids);
            self.areas.push(Area { spot: ids, table: t, column: None });
            self.generations.push(live.generation);
            self.first_column.push(self.columns.len());
            for (c, column) in table.columns.iter().enumerate() {
                let at: LiveColumn = item(memory, live.columns, c).ok_or_else(|| {
                    bad(format!("table {name}, field {}: its entry is outside the memory of the game", column.name))
                })?;
                let values = place(
                    at.values,
                    column.size.into(),
                    at.stride,
                    column.kind.align(),
                    &format_args!("field {}", column.name),
                )?;
                self.columns.push(values);
                self.areas.push(Area { spot: values, table: t, column: Some(c) });
            }
        }
        self.overlaps(description)?;

        let (start, bytes) = (outbox.commands as usize, outbox.command_bytes as usize);
        if bytes > MAX_LIST {
            return Err(bad(format!("{bytes} bytes of commands in one tick are more than the limit of {MAX_LIST}")));
        }
        self.commands = if bytes == 0 { 0..0 } else { start..start + bytes };
        if self.commands.end > memory.len() {
            return Err(bad(format!(
                "the commands at {start:#x} with {bytes} bytes are outside the memory of the game"
            )));
        }
        Ok(())
    }

    /// Two columns may share a range only if they take turns in it, as fields of one struct do.
    fn overlaps(&mut self, description: &Description) -> Result<(), GameError> {
        self.areas.retain(|a| a.spot.end > a.spot.start);
        self.areas.sort_unstable_by_key(|a| a.spot.start);
        for (i, a) in self.areas.iter().enumerate() {
            for b in self.areas[i + 1..].iter().take_while(|b| b.spot.start < a.spot.end) {
                let shift = b.spot.start - a.spot.start;
                let apart = a.spot.stride == b.spot.stride && {
                    let inside = shift % a.spot.stride;
                    inside >= a.spot.size && inside + b.spot.size <= a.spot.stride
                };
                if !apart {
                    let name = |a: &Area| {
                        let table = &description.tables[a.table];
                        a.column.map_or(format!("the row ids of {}", table.name), |c| {
                            format!("{}.{}", table.name, table.columns[c].name)
                        })
                    };
                    return Err(GameError::output(format!("{} and {} overlap", name(a), name(b))));
                }
            }
        }
        Ok(())
    }

    /// The tables inside the memory this layout was read from.
    pub fn view<'a>(&'a self, memory: &'a [u8]) -> View<'a> {
        View { layout: self, memory }
    }
}

/// Checks one list of values. Without rows, the address means nothing and is not looked at.
fn spot(memory: usize, address: u32, rows: u32, size: u32, stride: u32, align: u32) -> Result<Spot, String> {
    if rows == 0 {
        return Ok(Spot { start: 0, end: 0, size: size as usize, stride: size as usize });
    }
    if stride < size || !stride.is_multiple_of(align) {
        return Err(format!("a distance of {stride} bytes does not fit values of {size} bytes"));
    }
    if !address.is_multiple_of(align) {
        return Err(format!("the address {address:#x} is not a multiple of {align}"));
    }
    // 64 bits hold the largest possible product, so this cannot overflow.
    let end = u64::from(address) + u64::from(rows - 1) * u64::from(stride) + u64::from(size);
    if end > memory as u64 {
        return Err(format!("{rows} rows from {address:#x} end outside the memory of the game"));
    }
    Ok(Spot { start: address as usize, end: end as usize, size: size as usize, stride: stride as usize })
}

/// Reads one record, if it is inside the memory and aligned.
fn one<T: Pod>(memory: &[u8], address: u32) -> Option<T> {
    item(memory, address, 0)
}
fn item<T: Pod>(memory: &[u8], address: u32, index: usize) -> Option<T> {
    let start = (address as usize).checked_add(index.checked_mul(size_of::<T>())?)?;
    let bytes = memory.get(start..start.checked_add(size_of::<T>())?)?;
    (address as usize).is_multiple_of(align_of::<T>()).then(|| bytemuck::pod_read_unaligned(bytes))
}

pub struct View<'a> {
    layout: &'a Layout,
    memory: &'a [u8],
}

impl Source for View<'_> {
    fn ids(&self, table: usize) -> &[RowId] {
        let spot = self.layout.tables[table];
        // Aligned to 8 inside the memory, which itself starts at a page.
        bytemuck::try_cast_slice(&self.memory[spot.start..spot.end]).expect("the address was checked")
    }
    fn values(&self, table: usize, column: usize) -> Values<'_> {
        let spot = self.layout.columns[self.layout.first_column[table] + column];
        Values::new(&self.memory[spot.start..spot.end], spot.size, spot.stride)
    }
}
