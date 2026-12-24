use std::fmt;

/// What kind of mistake a game made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The module cannot be used at all.
    Refused,
    /// The code of the game stopped itself, for example with a failed `unwrap`.
    Panicked,
    /// The code did something impossible, for example read outside its memory.
    Trapped,
    /// A call took too long. Only development builds notice this themselves.
    TimedOut,
    /// The game wanted more memory than it may have.
    OutOfMemory,
    /// The game finished its tick, but its tables or commands are not usable.
    BadOutput,
}

/// An error of one game. The engine and other games are not affected.
///
/// The text may contain words chosen by the game. Show it as such.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameError {
    pub kind: ErrorKind,
    pub message: String,
}

impl GameError {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> GameError {
        GameError { kind, message: message.into() }
    }
    pub(crate) fn refused(message: impl Into<String>) -> GameError {
        GameError::new(ErrorKind::Refused, message)
    }
    pub(crate) fn output(message: impl Into<String>) -> GameError {
        GameError::new(ErrorKind::BadOutput, message)
    }
}

impl fmt::Display for GameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for GameError {}
