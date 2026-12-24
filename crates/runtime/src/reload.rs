//! Moves tables from one version of a game to the next.
//!
//! The engine writes the old tables into the inbox of `migrate`. The new game takes every field
//! whose number, type and size it knows. If only the type changed, and every value of the old type
//! fits the new one exactly, the engine adds the converted values. Everything else gets its
//! default, and the code of the author can still read the old values.

use crate::{
    GameError, Tables,
    tables::{Table, Values},
};
use game_interface::{
    description::{self, Description, Kind},
    inbox::{self, OldColumn, OldTable},
    records,
};
use std::fmt;

/// What happened to one table or field during a reload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The table is new and starts empty.
    TableAdded(String),
    /// The new version has no such table. Its rows are gone after `migrate`.
    TableRemoved { name: String, rows: usize },
    /// The field is new and has its default in every row.
    FieldAdded(String),
    /// The new version has no such field.
    FieldRemoved(String),
    /// The type changed and every value was carried over.
    Converted { field: String, from: String, to: String },
    /// The type changed in a way that could lose something, so the field has its default.
    Reset { field: String, from: String, to: String },
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Note::TableAdded(name) => write!(f, "{name}: new table, empty"),
            Note::TableRemoved { name, rows } => write!(f, "{name}: table removed, with {rows} rows"),
            Note::FieldAdded(field) => write!(f, "{field}: new, has its default"),
            Note::FieldRemoved(field) => write!(f, "{field}: removed"),
            Note::Converted { field, from, to } => write!(f, "{field}: changed from {from} to {to}, values kept"),
            Note::Reset { field, from, to } => {
                write!(
                    f,
                    "{field}: changed from {from} to {to}, has its default. Use migrate() to calculate it from the old values"
                )
            }
        }
    }
}

/// Adds the old tables to an inbox.
pub fn write(
    old: &Tables<'_>,
    generations: &[u32],
    new: &Description,
    out: &mut Vec<u8>,
) -> Result<Vec<Note>, GameError> {
    let mut notes = Vec::new();
    for (table, generation) in old.iter().zip(generations) {
        let target = new.tables.iter().find(|t| t.number == table.info.number);
        if target.is_none() {
            notes.push(Note::TableRemoved { name: table.info.name.clone(), rows: table.rows() });
        }
        write_table(&table, *generation, target, out, &mut notes)?;
    }
    for table in &new.tables {
        if !old.iter().any(|t| t.info.number == table.number) {
            notes.push(Note::TableAdded(table.name.clone()));
        }
    }
    Ok(notes)
}

fn write_table(
    table: &Table<'_>,
    generation: u32,
    target: Option<&description::Table>,
    out: &mut Vec<u8>,
    notes: &mut Vec<Note>,
) -> Result<(), GameError> {
    let mut columns: Vec<(OldColumn, Vec<u8>)> = Vec::new();
    let mut add = |number, kind: Kind, size, values| {
        columns.push((OldColumn { number, kind: kind as u16, size, values: 0, reserved: 0 }, values));
    };
    for column in table.columns() {
        let from = column.info;
        let wanted = target.map(|t| t.columns.iter().find(|c| c.number == from.number));
        if let Some(Some(to)) = wanted {
            let field = format!("{}.{}", table.info.name, to.name);
            let changed = (type_name(from), type_name(to));
            if (from.kind, from.size) != (to.kind, to.size) {
                notes.push(match convert(&column.values, from, to) {
                    Some(values) => {
                        add(from.number, to.kind, to.size, values);
                        Note::Converted { field, from: changed.0, to: changed.1 }
                    }
                    None => Note::Reset { field, from: changed.0, to: changed.1 },
                });
            }
        } else if wanted.is_some() {
            notes.push(Note::FieldRemoved(format!("{}.{}", table.info.name, from.name)));
        }
        let packed =
            column.values.dense().map_or_else(|| column.values.iter().flatten().copied().collect(), <[u8]>::to_vec);
        add(from.number, from.kind, from.size, packed);
    }
    for to in target.iter().flat_map(|t| &t.columns) {
        if !table.info.columns.iter().any(|c| c.number == to.number) {
            notes.push(Note::FieldAdded(format!("{}.{}", table.info.name, to.name)));
        }
    }

    let ids: &[u8] = bytemuck::cast_slice(table.ids());
    let mut at = size_of::<OldTable>() + columns.len() * size_of::<OldColumn>() + ids.len();
    for (column, values) in &mut columns {
        column.values =
            u32::try_from(at).map_err(|_| GameError::refused("the tables of the old version are larger than 4 GB"))?;
        values.resize(values.len().next_multiple_of(8), 0);
        at += values.len();
    }
    u32::try_from(at).map_err(|_| GameError::refused("the tables of the old version are larger than 4 GB"))?;
    let head =
        OldTable { number: table.info.number, rows: table.rows() as u32, generation, columns: columns.len() as u32 };
    let list: Vec<OldColumn> = columns.iter().map(|c| c.0).collect();
    let mut parts: Vec<&[u8]> = vec![bytemuck::bytes_of(&head), bytemuck::cast_slice(&list), ids];
    parts.extend(columns.iter().map(|c| c.1.as_slice()));
    records::append(out, inbox::kinds::OLD_TABLE, &parts);
    Ok(())
}

fn type_name(column: &description::Column) -> String {
    match column.kind {
        Kind::Bytes | Kind::Text => format!("{:?}<{}>", column.kind, column.size),
        kind => format!("{kind:?}"),
    }
}

/// A number of any kind. Whole numbers and floats are kept apart, because no single type holds
/// all of both exactly.
#[derive(Clone, Copy)]
enum Number {
    Whole(i128),
    Float(f64),
}

fn number(kind: Kind, v: &[u8]) -> Option<Number> {
    macro_rules! read {
        ($t:ty) => {
            <$t>::from_le_bytes(v.try_into().ok()?)
        };
    }
    Some(match kind {
        Kind::Bool | Kind::U8 => Number::Whole(v[0].into()),
        Kind::I8 => Number::Whole(read!(i8).into()),
        Kind::U16 => Number::Whole(read!(u16).into()),
        Kind::I16 => Number::Whole(read!(i16).into()),
        Kind::U32 => Number::Whole(read!(u32).into()),
        Kind::I32 => Number::Whole(read!(i32).into()),
        Kind::U64 => Number::Whole(read!(u64).into()),
        Kind::I64 => Number::Whole(read!(i64).into()),
        Kind::F32 => Number::Float(read!(f32).into()),
        Kind::F64 => Number::Float(read!(f64)),
        _ => return None,
    })
}

/// Bits of whole numbers a kind can hold: (for the value, whether negative ones are possible).
fn range(kind: Kind) -> Option<(u32, bool)> {
    Some(match kind {
        Kind::Bool => (1, false),
        Kind::U8 => (8, false),
        Kind::I8 => (7, true),
        Kind::U16 => (16, false),
        Kind::I16 => (15, true),
        Kind::U32 => (32, false),
        Kind::I32 => (31, true),
        Kind::U64 => (64, false),
        Kind::I64 => (63, true),
        // Floats hold every whole number up to this size exactly.
        Kind::F32 => (24, true),
        Kind::F64 => (53, true),
        _ => return None,
    })
}

/// Whether every value of `from` exists in `to`. Decided by type alone, never by the values that
/// happen to be there: otherwise a reload would work today and fail tomorrow.
fn always_fits(from: Kind, to: Kind) -> bool {
    let float = |k| matches!(k, Kind::F32 | Kind::F64);
    match (range(from), range(to)) {
        _ if float(from) => from == Kind::F32 && to == Kind::F64,
        _ if to == Kind::Bool => false,
        (Some((bits, negative)), Some((room, may_be_negative))) => bits <= room && (!negative || may_be_negative),
        _ => false,
    }
}

fn convert(values: &Values<'_>, from: &description::Column, to: &description::Column) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    if from.kind == Kind::Text && to.kind == Kind::Text && to.size > from.size {
        for v in values.iter() {
            out.extend_from_slice(v);
            out.resize(out.len() + usize::from(to.size - from.size), 0);
        }
        return Some(out);
    }
    if !always_fits(from.kind, to.kind) {
        return None;
    }
    for v in values.iter() {
        match (number(from.kind, v)?, to.kind) {
            (Number::Float(n), _) => out.extend_from_slice(&n.to_le_bytes()), // only f32 to f64
            (Number::Whole(n), Kind::F32) => out.extend_from_slice(&(n as f32).to_le_bytes()),
            (Number::Whole(n), Kind::F64) => out.extend_from_slice(&(n as f64).to_le_bytes()),
            // Little-endian, so the first bytes are the number in the smaller type.
            (Number::Whole(n), _) => out.extend_from_slice(&n.to_le_bytes()[..usize::from(to.size)]),
        }
    }
    Some(out)
}

/// The description is identical on both ends. Pack directly into the next call's buffer.
pub(crate) fn snapshot(table: &Table<'_>, out: &mut Vec<u8>) {
    let ids = table.ids();
    let head = OldTable {
        number: table.info.number,
        rows: ids.len() as u32,
        generation: ids.iter().map(|id| id.generation()).max().unwrap_or(0),
        columns: table.info.columns.len() as u32,
    };
    let mut at = size_of::<OldTable>() + table.info.columns.len() * size_of::<OldColumn>() + size_of_val(ids);
    let mut list = [OldColumn { number: 0, kind: 0, size: 0, values: 0, reserved: 0 }; description::MAX_COLUMNS];
    for (field, info) in list.iter_mut().zip(&table.info.columns) {
        *field =
            OldColumn { number: info.number, kind: info.kind as u16, size: info.size, values: at as u32, reserved: 0 };
        at += (ids.len() * usize::from(info.size)).next_multiple_of(8);
    }
    let record = records::Head { kind: inbox::kinds::OLD_TABLE, reserved: 0, bytes: at as u32 };
    out.extend_from_slice(bytemuck::bytes_of(&record));
    out.extend_from_slice(bytemuck::bytes_of(&head));
    out.extend_from_slice(bytemuck::cast_slice(&list[..head.columns as usize]));
    out.extend_from_slice(bytemuck::cast_slice(ids));
    for column in table.columns() {
        if let Some(values) = column.values.dense() {
            out.extend_from_slice(values);
        } else {
            for value in column.values.iter() {
                out.extend_from_slice(value);
            }
        }
        out.resize(out.len().next_multiple_of(8), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn try_convert(from: Kind, bytes: &[u8], to: Kind) -> Option<Vec<u8>> {
        let column = |kind: Kind| description::Column {
            name: "x".into(),
            number: 1,
            kind,
            size: kind.size().unwrap(),
            role: None,
            of: 0,
        };
        let (from, to) = (column(from), column(to));
        convert(&Values::new(bytes, from.size.into(), from.size.into()), &from, &to)
    }

    #[test]
    fn numbers_are_converted_only_when_nothing_can_be_lost() {
        assert_eq!(try_convert(Kind::U32, &7u32.to_le_bytes(), Kind::U64), Some(7u64.to_le_bytes().to_vec()));
        assert_eq!(try_convert(Kind::I16, &(-3i16).to_le_bytes(), Kind::I64), Some((-3i64).to_le_bytes().to_vec()));
        assert_eq!(try_convert(Kind::I16, &(-3i16).to_le_bytes(), Kind::F32), Some((-3f32).to_le_bytes().to_vec()));
        assert_eq!(
            try_convert(Kind::U32, &u32::MAX.to_le_bytes(), Kind::F64),
            Some(f64::from(u32::MAX).to_le_bytes().to_vec())
        );
        assert_eq!(try_convert(Kind::F32, &1.5f32.to_le_bytes(), Kind::F64), Some(1.5f64.to_le_bytes().to_vec()));
        assert_eq!(try_convert(Kind::Bool, &[1], Kind::U8), Some(vec![1]));
        for (from, to) in [
            (Kind::U32, Kind::F32),
            (Kind::I8, Kind::U64),
            (Kind::U64, Kind::U32),
            (Kind::F64, Kind::F32),
            (Kind::F32, Kind::I32),
            (Kind::U8, Kind::Bool),
            (Kind::Vec3, Kind::F32),
            (Kind::U64, Kind::I64),
        ] {
            assert_eq!(try_convert(from, &vec![0; from.size().unwrap().into()], to), None, "{from:?} to {to:?}");
        }
    }
}
