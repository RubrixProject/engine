//! Systems without a sandbox. Refuses to run a stranger's game, and says so.

use crate::{Memory, Options, Protection};
use std::{
    fs::File,
    io::{self, Error, ErrorKind},
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

const MISSING: &str = "there is no sandbox for this system yet, so games of others cannot run here safely. \
     To run your own game anyway, switch the protection off";

/// Cannot exist, because there is no sandbox.
#[derive(Debug)]
pub enum Profile {}

impl Profile {
    pub fn open(_name: &str) -> io::Result<Profile> {
        Err(Error::new(ErrorKind::Unsupported, MISSING))
    }
    pub fn temporary() -> io::Result<Profile> {
        Err(Error::new(ErrorKind::Unsupported, MISSING))
    }
    pub fn remove(self) -> io::Result<()> {
        match self {}
    }
}

pub fn open_for_restricted_programs(_folder: &Path) -> io::Result<()> {
    Ok(())
}

pub struct Child(Mutex<std::process::Child>);

pub fn start(program: &Path, options: &Options<'_>) -> io::Result<(Child, File, File)> {
    if matches!(options.protection, Protection::Full(_)) {
        return Err(Error::new(ErrorKind::Unsupported, MISSING));
    }
    let mut command = Command::new(program);
    command.args(options.arguments).env_clear();
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let (input, output) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
    #[cfg(unix)]
    let (input, output) = (std::os::fd::OwnedFd::from(input), std::os::fd::OwnedFd::from(output));
    #[cfg(windows)]
    let (input, output) =
        (std::os::windows::io::OwnedHandle::from(input), std::os::windows::io::OwnedHandle::from(output));
    Ok((Child(Mutex::new(child)), input.into(), output.into()))
}

impl Child {
    fn with<R>(&self, work: impl FnOnce(&mut std::process::Child) -> R) -> R {
        work(&mut self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }
    pub fn id(&self) -> u32 {
        self.with(|c| c.id())
    }
    pub fn end(&self) {
        let _ = self.with(std::process::Child::kill);
    }
    pub fn wait(&self, limit: Duration) -> io::Result<Option<u32>> {
        let end = Instant::now() + limit;
        loop {
            if let Some(status) = self.with(std::process::Child::try_wait)? {
                return Ok(Some(status.code().map_or(u32::MAX, |c| c as u32)));
            }
            if Instant::now() >= end {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(5)); // the standard library cannot wait with a limit
        }
    }
    pub fn memory(&self) -> io::Result<Memory> {
        Err(Error::new(ErrorKind::Unsupported, "reading the memory of a process is not built for this system yet"))
    }
}

pub fn is_restricted() -> bool {
    false
}

/// Nothing is known yet that would be worth it on other systems.
pub fn return_unused_memory() {}

pub fn own_memory() -> io::Result<Memory> {
    Err(Error::new(ErrorKind::Unsupported, "reading the memory of a process is not built for this system yet"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn without_a_sandbox_only_the_unprotected_way_works() {
        assert!(Profile::open("x").unwrap_err().to_string().contains("no sandbox for this system"));
        let program = if cfg!(windows) { r"C:\Windows\System32\sort.exe" } else { "/usr/bin/sort" };
        let options = Options { arguments: &[], protection: Protection::None, memory: 1 << 30 };
        let (child, mut input, mut output) = start(Path::new(program), &options).unwrap();
        assert_eq!(child.wait(Duration::ZERO).unwrap(), None);
        input.write_all(b"second line\r\nfirst line\r\n").unwrap();
        drop(input);
        let mut text = String::new();
        output.read_to_string(&mut text).unwrap();
        assert_eq!(text.lines().map(str::trim_end).collect::<Vec<_>>(), ["first line", "second line"]);
        assert_eq!(child.wait(Duration::from_secs(10)).unwrap(), Some(0));
    }
}
