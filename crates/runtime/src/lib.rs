//! Runs one game module.
//!
//! The game keeps its world in its own memory. For every tick, [`Game`] writes an inbox, calls the
//! game once, and then reads tables and commands. Game and engine never touch the memory at the
//! same time, so all of this is safe Rust. The one exception is loading machine code, in
//! `cache.rs`.
//!
//! Everything a module says is checked before it is used. A wrong value is a [`GameError`] for
//! that game, never a panic.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use runtime::{Engine, Game, Inbox, Settings, Start};
//!
//! let engine = Engine::new(Settings::default())?;
//! let code = engine.compile(&std::fs::read("counter.wasm")?)?;
//! let mut game = Game::new(&code)?;
//! game.start(&Start::default())?;
//! game.tick(&Inbox::new())?;
//! game.with_tables(|tables| println!("{} tables", tables.iter().count()));
//! # Ok(()) }
//! ```

// See Cargo.toml.
use memchr as _;
#[cfg(windows)]
use windows_sys as _;

mod cache;
mod checkpoint;
mod code;
mod error;
mod game;
mod layout;
mod output;
mod reload;
mod settings;
mod tables;

pub use cache::{Key, NotUsable};
pub use checkpoint::Checkpoint;
pub use code::{Code, Engine};
pub use error::{ErrorKind, GameError};
pub use game::{Game, LogLine, Start, digest, step};
pub use game_interface::{
    Level, RowId, buttons,
    command::{BadCommand, Command},
    description::{Description, Kind},
    inbox::{Inbox, Input},
};
pub use output::Commands;
pub use reload::Note;
pub use settings::{Limits, Mode, Settings};
pub use tables::{Brought, Column, Order, Seen, Source, Table, Tables, Values, check_values};
