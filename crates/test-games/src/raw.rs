use bytemuck::{Pod, bytes_of};
use game_interface::{
    SECTION, VERSION,
    description::{ColumnEntry, Header, Kind, TableEntry},
    live::{LiveColumn, LiveTable, Outbox},
};
use std::fmt::Write;

/// Name, number, and columns with name, number, kind and size.
pub type TableText<'a> = (&'a str, u32, &'a [(&'a str, u32, Kind, u16)]);

/// Writes a description without checking any rule.
pub fn describe(tables: &[TableText<'_>]) -> Vec<u8> {
    let (mut entries, mut columns, mut names) = (Vec::new(), Vec::new(), Vec::new());
    for (name, number, fields) in tables {
        let first_column = (columns.len() / size_of::<ColumnEntry>()) as u32;
        let at = names.len() as u32;
        names.extend_from_slice(name.as_bytes());
        entries.extend_from_slice(bytes_of(&TableEntry {
            number: *number,
            marks: 0,
            first_column,
            columns: fields.len() as u32,
            name: at,
            name_bytes: name.len() as u32,
        }));
        for (name, number, kind, size) in *fields {
            let entry = ColumnEntry {
                number: *number,
                kind: *kind as u16,
                size: *size,
                role: 0,
                reserved: 0,
                of: 0,
                name: names.len() as u32,
                name_bytes: name.len() as u32,
            };
            columns.extend_from_slice(bytes_of(&entry));
            names.extend_from_slice(name.as_bytes());
        }
    }
    let head = Header {
        major: VERSION.major,
        minor: VERSION.minor,
        tables: tables.len() as u32,
        columns: (columns.len() / size_of::<ColumnEntry>()) as u32,
        name_bytes: names.len() as u32,
        ticks: 30,
    };
    [bytes_of(&head), &entries, &columns, &names].concat()
}

/// The table that every [`Raw`] module has unless it says otherwise.
pub fn unit_table() -> TableText<'static> {
    ("unit", 1, &[("pos", 1, Kind::Vec3, 12), ("alive", 2, Kind::Bool, 1), ("hp", 3, Kind::F32, 4)])
}

/// A module made by hand. By default it is a good game with one table of four units, and every
/// test breaks exactly one thing.
#[derive(Clone)]
pub struct Raw {
    pub description: Vec<u8>,
    /// Functions, globals and imports to add. Imports must come first in a module.
    pub imports: String,
    pub extra: String,
    pub memory: String,
    /// Bodies of the functions, without their result.
    pub reserve: String,
    pub start: String,
    pub tick: String,
    pub migrate: String,
    pub outbox: Outbox,
    pub table: LiveTable,
    pub columns: [LiveColumn; 3],
    pub ids: [u64; 4],
    pub commands: Vec<u8>,
}

impl Raw {
    pub const OUTBOX: u32 = 0x100;
    pub const TABLES: u32 = 0x140;
    pub const COLUMNS: u32 = 0x180;
    pub const IDS: u32 = 0x1000;
    pub const POS: u32 = 0x2000;
    pub const ALIVE: u32 = 0x3000;
    pub const HP: u32 = 0x4000;
    pub const COMMANDS: u32 = 0x5000;
    pub const INBOX: u32 = 0x20000;

    pub fn set_commands(&mut self, list: Vec<u8>) {
        self.outbox.command_bytes = list.len() as u32;
        self.commands = list;
    }

    pub fn text(&self) -> String {
        let mut t = String::from("(module\n");
        writeln!(t, "{}\n(memory (export \"memory\") {})", self.imports, self.memory).unwrap();
        writeln!(t, "(func (export \"reserve\") (param i32) (result i32) {} (i32.const {}))", self.reserve, Raw::INBOX)
            .unwrap();
        for (name, body) in [("start", &self.start), ("tick", &self.tick), ("migrate", &self.migrate)] {
            writeln!(
                t,
                "(func ${name} (export \"{name}\") (param i32) (result i32) {body} (i32.const {}))",
                Raw::OUTBOX
            )
            .unwrap();
        }
        writeln!(t, "{}", self.extra).unwrap();
        data(&mut t, Raw::OUTBOX, &self.outbox);
        data(&mut t, Raw::TABLES, &self.table);
        data(&mut t, Raw::COLUMNS, &self.columns);
        data(&mut t, Raw::IDS, &self.ids);
        writeln!(t, "(data (i32.const {}) \"{}\")", Raw::COMMANDS, escape(&self.commands)).unwrap();
        writeln!(t, "(@custom \"{SECTION}\" \"{}\")\n)", escape(&self.description)).unwrap();
        t
    }
    pub fn build(&self) -> Vec<u8> {
        let text = self.text();
        wat::parse_str(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
    }
}

fn data<T: Pod>(out: &mut String, at: u32, content: &T) {
    writeln!(out, "(data (i32.const {at}) \"{}\")", escape(bytes_of(content))).unwrap();
}
fn escape(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        write!(s, "\\{b:02x}").unwrap();
        s
    })
}

impl Default for Raw {
    fn default() -> Self {
        let id = |slot: u64| (slot + 1) << 32 | slot;
        Raw {
            description: describe(&[unit_table()]),
            imports: String::new(),
            extra: String::new(),
            memory: "4".into(),
            reserve: String::new(),
            start: String::new(),
            tick: String::new(),
            migrate: String::new(),
            outbox: Outbox { tables: Raw::TABLES, table_count: 1, commands: Raw::COMMANDS, command_bytes: 0 },
            table: LiveTable { rows: 4, generation: 4, ids: Raw::IDS, columns: Raw::COLUMNS, column_count: 3 },
            columns: [
                LiveColumn { values: Raw::POS, stride: 12 },
                LiveColumn { values: Raw::ALIVE, stride: 1 },
                LiveColumn { values: Raw::HP, stride: 4 },
            ],
            ids: [id(0), id(1), id(2), id(3)],
            commands: Vec::new(),
        }
    }
}
