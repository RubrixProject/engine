//! Runs games of strangers and survives them.
//!
//! Every game lives in a restricted process of its own (`sandbox`), started from the program
//! `game-host`. This library starts it, gives it everything through a pipe, waits for its answers
//! with a deadline, and keeps its last checkpoint. When the process hangs, crashes or talks
//! nonsense, it is ended, and the game continues from the checkpoint in a new one.
//!
//! It knows nothing about windows, players or logins, because launcher and server both use it.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use supervisor::{Event, Inbox, Setup, Start, Supervisor};
//!
//! let supervisor = Supervisor::new(Setup::new("game-host.exe", "build/run"))?;
//! let mut game = supervisor.start("my-game", std::fs::read("my_game.wasm")?, Start::default())?;
//! loop {
//!     match game.tick(&Inbox::new())? {
//!         Event::Ticked(tick) if tick.ended.is_some() => break,
//!         Event::Ticked(_) => {}
//!         Event::Restarted { why, tick } => eprintln!("{why}. Continues from tick {tick}"),
//!     }
//! }
//! # Ok(()) }
//! ```

mod cache;
mod process;
pub mod protocol;
pub mod relay;
mod running;
pub mod simulator;

pub use game_interface::{Level, buttons, inbox::Inbox, inbox::Input};
pub use process::{Cause, Failure};
pub use protocol::{Limits, Log, Rows, Scenery, Start, Ticked, View};
pub use running::{Deadlines, Event, GaveUp, Loading, Protect, Running, Setup, Supervisor};

/// Limit the local build artifact before putting it on the supervisor pipe.
pub fn level_file(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let limit = 256 << 20;
    std::fs::File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() as u64 > limit {
        return Err(std::io::Error::other("expected a nonempty level up to 256 MiB"));
    }
    Ok(bytes)
}

/// Assemble the exact cooked bytes in memory. Only the restricted process parses
/// them. The file names are digests, including for all appended asset records.
pub fn installed_level(path: &std::path::Path, module: &[u8]) -> Result<(String, Vec<u8>), String> {
    use package_format::{CURRENT, Game, LIMIT, Release};
    use std::{fs::File, io::Read};
    let read = |path: &std::path::Path, limit: u64, out: &mut Vec<u8>| {
        File::open(path)
            .and_then(|f| f.take(limit + 1).read_to_end(out))
            .map_err(|e| format!("Reading game content: {e}"))
    };
    let mut raw = Vec::new();
    read(path, LIMIT as u64, &mut raw)?;
    let release = Release::parse(&raw)?;
    let game = release.game;
    if (game.engine, game.interface, game.wire) != CURRENT {
        return Err("This runtime does not support this game version.".into());
    }
    game.files[0].check(module)?;
    Game::check_kind(0, module)?;
    let base = path.parent().ok_or("Missing content directory")?;
    let mut level = Vec::new();
    for file in &game.files[1..game.files.len() - 1] {
        let at = level.len();
        read(&base.join(&file.0), file.1.into(), &mut level)?;
        file.check(&level[at..])?;
    }
    Game::check_kind(1, &level)?;
    Ok((release.id, level))
}
