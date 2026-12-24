//! Starts a program that may do almost nothing.
//!
//! It cannot read files of the user, use the network, start programs, or see the clipboard. It
//! gets two pipes, and everything it needs comes through them. When its [`Child`] is dropped, it
//! ends, together with everything it could have started.
//!
//! | System | How |
//! |---|---|
//! | Windows | AppContainer without capabilities, and a job object |
//! | Others | Not built yet. [`Protection::Full`] is refused |

use std::{
    fs::{self, File},
    io::{self, Error, ErrorKind},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

// Also compiled for tests on Windows, so that it does not break unnoticed.
#[cfg(any(not(windows), test))]
#[cfg_attr(windows, allow(dead_code))]
mod other;
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;

#[cfg(not(windows))]
use other as system;
#[cfg(windows)]
use windows as system;

pub use system::Profile;

/// A copy of a program in a folder that restricted processes may read.
///
/// They may not read the folder where Cargo or an installer puts programs, and we do not open that
/// one for them.
#[derive(Clone, Debug)]
pub struct Program {
    path: PathBuf,
    hash: String,
}

/// So many versions of a program stay installed. Older ones may still run in another window.
const KEEP: usize = 4;

impl Program {
    /// Copies `source` below `folder`, unless this version is there already. Everybody's restricted
    /// processes will be able to read `folder`, so it should hold nothing else.
    pub fn install(source: &Path, folder: &Path) -> io::Result<Program> {
        let failed = |what: &str, e: Error| Error::new(e.kind(), format!("{what} {}: {e}", source.display()));
        let content = fs::read(source).map_err(|e| failed("cannot read", e))?;
        let hash = blake3::hash(&content).to_hex().to_string();
        let name = source.file_name().ok_or_else(|| failed("not a program:", ErrorKind::InvalidInput.into()))?;
        let versions = folder.join(source.file_stem().unwrap_or(name));
        let home = versions.join(&hash[..32]);
        let path = home.join(name);
        if fs::metadata(&path).is_ok_and(|m| m.len() == content.len() as u64) {
            return Ok(Program { path, hash });
        }
        let copy = || {
            fs::create_dir_all(folder)?;
            system::open_for_restricted_programs(folder)?;
            fs::create_dir_all(&home)?;
            // Others may do the same right now, so only a complete file gets the name.
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let part = home.join(format!("{}-{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            fs::write(&part, &content)?;
            let done = fs::rename(&part, &path);
            if done.is_err() {
                let _ = fs::remove_file(&part);
            }
            if path.exists() { Ok(()) } else { done }
        };
        copy().map_err(|e| failed("cannot install", e))?;
        remove_old(&versions, &home);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
        Ok(Program { path, hash })
    }
    /// The program where it is, for [`Protection::None`]. Restricted processes cannot read most folders.
    pub fn in_place(path: &Path) -> io::Result<Program> {
        Ok(Program { path: path.into(), hash: blake3::hash(&fs::read(path)?).to_hex().to_string() })
    }
    /// BLAKE3 of the program. Names this exact build.
    pub fn hash(&self) -> &str {
        &self.hash
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Removes all but the newest versions. One that is still running cannot be removed, and stays.
fn remove_old(versions: &Path, current: &Path) {
    let Ok(entries) = fs::read_dir(versions) else { return };
    let mut all: Vec<_> = entries
        .flatten()
        .filter(|e| e.path() != current)
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    all.sort();
    for (_, old) in all.iter().rev().skip(KEEP - 1) {
        let _ = fs::remove_dir_all(old);
    }
}

/// How a program is started.
#[derive(Clone, Copy, Debug)]
pub enum Protection<'a> {
    /// For everything that comes from strangers. Fails on systems where we have no sandbox.
    Full(&'a Profile),
    /// Without any protection. Only for the author's own game during development, and for tests.
    None,
}

/// Limits and arguments of a new process.
#[derive(Clone, Copy, Debug)]
pub struct Options<'a> {
    pub arguments: &'a [&'a str],
    pub protection: Protection<'a>,
    /// The most memory it may have, in bytes. More is refused, which usually ends the program.
    pub memory: u64,
}

/// A running program. Dropping this ends it.
pub struct Child {
    system: system::Child,
    input: Option<File>,
    output: Option<File>,
}

/// Memory of a process in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    /// What is in RAM right now, shared parts included.
    pub resident: u64,
    /// What belongs to this process alone, wherever it is.
    pub private: u64,
}

impl Memory {
    /// Of the program that asks.
    pub fn of_this_program() -> io::Result<Memory> {
        system::own_memory()
    }

    /// Returns memory that this program has freed, but that the system keeps for its next allocations. Good for one call
    /// soon after the start, because whoever loads a lot leaves a lot behind.
    pub fn return_unused() {
        system::return_unused_memory();
    }
}

impl Program {
    /// Starts the program without a window and with a nearly empty environment.
    pub fn start(&self, options: &Options<'_>) -> io::Result<Child> {
        let (system, input, output) = system::start(&self.path, options)
            .map_err(|e| Error::new(e.kind(), format!("cannot start {}: {e}", self.path.display())))?;
        Ok(Child { system, input: Some(input), output: Some(output) })
    }
}

impl Child {
    /// Where the program reads. Closing it tells the program to end.
    pub fn take_input(&mut self) -> Option<File> {
        self.input.take()
    }
    /// What the program writes. Ends when the program does.
    pub fn take_output(&mut self) -> Option<File> {
        self.output.take()
    }
    pub fn id(&self) -> u32 {
        self.system.id()
    }
    /// Ends the program at once, whatever it is doing.
    pub fn end(&self) {
        self.system.end();
    }
    /// Waits until the program has ended, and returns its exit code. `None` if it still runs.
    pub fn wait(&self, limit: Duration) -> io::Result<Option<u32>> {
        self.system.wait(limit)
    }
    pub fn memory(&self) -> io::Result<Memory> {
        self.system.memory()
    }
}

/// Was the program that asks started with [`Protection::Full`]?
pub fn is_restricted() -> bool {
    system::is_restricted()
}

/// Words for the exit code of a program, also for those that Windows gives to crashed ones.
pub fn explain(code: u32) -> String {
    let known = match code {
        0xc000_0005 => ": it read or wrote a wrong address",
        0xc000_001d => ": the processor did not know an instruction",
        0xc000_00fd => ": its stack was full",
        0xc000_0409 => ": it stopped itself",
        0xc000_0017 | 0xc000_012d => ": there was not enough memory",
        _ => "",
    };
    if code < 0x1000 { format!("with code {code}{known}") } else { format!("with code {code:#x}{known}") }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.end();
        // Usually takes a few milliseconds. Afterwards its files and its profile can be removed.
        let _ = self.wait(Duration::from_secs(5));
    }
}
