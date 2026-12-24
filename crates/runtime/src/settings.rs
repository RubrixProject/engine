use std::time::Duration;

/// How games are compiled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Full speed. An endless loop does not end by itself: a supervisor has to end the process.
    #[default]
    Release,
    /// For the author of a game. A call that takes too long ends with an error that names the
    /// line. Costs 5 to 38 percent of speed on ordinary code.
    Development,
}

/// What one game may use. Everything is refused beyond these, so nothing a game says decides
/// how much memory or time the engine spends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Size of a module in bytes.
    pub module: usize,
    /// Memory of the game in bytes.
    pub memory: usize,
    /// Stack of the game in bytes. The thread that calls the game needs at least twice as much.
    pub stack: usize,
    /// Rows of one table.
    pub rows: usize,
    /// Log text of one call in bytes. More is counted and dropped.
    pub log: usize,
    /// Time for one call. Only [`Mode::Development`] enforces it here.
    pub call: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            module: 32 << 20,
            memory: 256 << 20,
            stack: 512 << 10,
            rows: 1 << 20,
            log: 16 << 10,
            call: Duration::from_secs(1),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub mode: Mode,
    pub limits: Limits,
    /// Names the exact build of the program that runs games. Machine code of another build is
    /// never used. A program that caches machine code must set it, for example to its own hash.
    pub build: String,
}
