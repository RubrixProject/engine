//! One game process, and what can go wrong with it.

use crate::protocol::{Broken, FromHost, Link, Log, ToHost};
use game_interface::plain;
use sandbox::{Child, Memory, Options, Program, explain};
use std::{
    fmt, io,
    time::{Duration, Instant},
};

/// Who or what failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Cause {
    /// The game made a mistake that its process noticed: a panic, a wrong address, too much memory.
    Game,
    /// No answer within the deadline.
    Silent,
    /// The process ended.
    Died,
    /// The process said something that makes no sense. Its game may have taken it over.
    Nonsense,
    /// This computer could not start the process or read a file.
    System,
}

/// Something went wrong with one game.
///
/// The text may contain words chosen by the game. It is safe to print, but do not believe it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub cause: Cause,
    pub message: String,
    /// What the game wrote before that.
    pub log: Log,
}

impl Failure {
    pub(crate) fn new(cause: Cause, message: impl Into<String>) -> Failure {
        Failure { cause, message: message.into(), log: Log::default() }
    }
    pub(crate) fn system(what: &str, error: &io::Error) -> Failure {
        Failure::new(Cause::System, format!("{what}: {error}"))
    }
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Failure {}

/// When we stop waiting.
#[derive(Clone, Copy)]
pub struct Deadline {
    limit: Duration,
    end: Instant,
}
impl Deadline {
    pub fn after(limit: Duration) -> Deadline {
        Deadline { limit, end: Instant::now() + limit }
    }
    fn left(&self) -> Duration {
        self.end.saturating_duration_since(Instant::now())
    }
}

/// A running process and the connection to it. Dropping this ends the process.
pub struct Process {
    link: Link<ToHost, FromHost>,
    child: Child,
}

impl Process {
    pub fn start(program: &Program, options: &Options<'_>, large: usize) -> Result<Process, Failure> {
        let mut child = program.start(options).map_err(|e| Failure::system("the game process does not start", &e))?;
        let pipes = child.take_output().zip(child.take_input()).expect("nobody took them yet");
        Ok(Process { link: Link::new(pipes.0, pipes.1, large), child })
    }
    pub fn id(&self) -> u32 {
        self.child.id()
    }
    pub fn memory(&self) -> io::Result<Memory> {
        self.child.memory()
    }

    pub fn send(&self, message: ToHost) {
        self.link.send(message);
    }
    /// The next message. A mistake of the game is an error here, too.
    pub fn receive(&self, doing: &str, deadline: Deadline) -> Result<FromHost, Failure> {
        match self.link.receive(deadline.left()) {
            Ok(FromHost::Failed { why, log }) => Err(Failure { cause: Cause::Game, message: why, log }),
            Ok(message) => Ok(message),
            Err(Broken::Silent) => Err(Failure::new(
                Cause::Silent,
                format!("{doing}: the game did not answer within {:?} and was ended. An endless loop?", deadline.limit),
            )),
            Err(Broken::Closed) => Err(self.ended(doing)),
            Err(Broken::Garbage(what)) => {
                Err(Failure::new(Cause::Nonsense, format!("{doing}: the game process sent {what}, and was ended")))
            }
        }
    }
    /// Says that there is nothing more to do, and waits until the process has ended by itself. Drivers may write down at
    /// the very end what they have learned.
    pub fn let_it_end(mut self, doing: &str, deadline: Deadline) -> Result<(), Failure> {
        self.link.close();
        match self.child.wait(deadline.left()) {
            Ok(Some(0)) => Ok(()),
            Ok(None) => {
                let message = format!("{doing}: the process did not end within {:?} and was ended", deadline.limit);
                Err(Failure::new(Cause::Silent, message))
            }
            Ok(Some(_)) | Err(_) => Err(self.ended(doing)),
        }
    }
    /// A message that is no answer to what we asked.
    pub fn unexpected(doing: &str, message: &FromHost) -> Failure {
        let name = message.name();
        Failure::new(Cause::Nonsense, format!("{doing}: the game process sent \"{name}\" unasked, and was ended"))
    }
    fn ended(&self, doing: &str) -> Failure {
        let what = match self.child.wait(Duration::from_secs(1)) {
            Ok(Some(code)) => format!("ended by itself, {}", explain(code)),
            Ok(None) => "closed its connection without ending, and was ended".into(),
            Err(e) => format!("is gone: {e}"),
        };
        Failure::new(Cause::Died, plain(format!("{doing}: the game process {what}").as_bytes(), 1000))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.child.end();
        self.link.close();
        // Both threads end with the process. Another program that was started in the same moment can
        // hold a pipe open. Then we leave them behind instead of waiting for it.
        let end = Instant::now() + Duration::from_secs(1);
        while !self.link.is_over() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
