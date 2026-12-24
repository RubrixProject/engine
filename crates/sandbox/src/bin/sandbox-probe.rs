//! Tries what a game must not do, and prints what happened. For the tests of this crate.
//!
//! `sandbox-probe <file> <port>`. Prints one line for each attempt: its name, then `ok` or the error.
//! `sandbox-probe eat` takes memory without end, `sandbox-probe crash` reads from address 0.
//! It never reads the content of the clipboard and never changes it.

use std::{
    fs,
    io::{self, Read},
    net::{SocketAddr, TcpStream},
    path::Path,
    process::Command,
    time::Duration,
};

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    match args.peek().map(String::as_str) {
        Some("eat") => return eat(),
        Some("crash") => return crash(),
        Some("child") => return,
        _ => {}
    }
    let (file, port) = (args.next().expect("file"), args.next().expect("port").parse().expect("number"));
    let report = |name: &str, result: io::Result<()>| match result {
        Ok(()) => println!("{name}: ok"),
        Err(e) => println!("{name}: {:?} {}", e.kind(), e.raw_os_error().unwrap_or(0)),
    };
    let file = Path::new(&file);
    report("read a file", fs::read(file).map(drop));
    report("list a folder", fs::read_dir(file.parent().expect("folder")).map(drop));
    report("write a file", fs::write(file.with_extension("written"), "x"));
    let connect = |address: ([u8; 4], u16)| {
        TcpStream::connect_timeout(&SocketAddr::from(address), Duration::from_secs(1)).map(drop)
    };
    report("connect to this computer", connect(([127, 0, 0, 1], port)));
    // An address that is reserved for documentation, so nobody is there.
    report("connect to the internet", connect(([192, 0, 2, 1], 9)));
    report("start a program", start());
    #[cfg(windows)]
    {
        report("take the clipboard", clipboard());
        report("open the parent process", parent());
    }
    println!("restricted: {}", sandbox::is_restricted());
    println!("environment: {}", std::env::vars().map(|(n, _)| n).collect::<Vec<_>>().join(" "));
    // The control for reading files: this program itself is readable.
    report("read the program", std::env::current_exe().and_then(fs::read).map(drop));
    // Stays until the other side closes the pipe, so that it can be measured.
    let _ = io::stdin().read(&mut [0]);
}

fn eat() {
    let mut all = Vec::new();
    loop {
        all.push(std::hint::black_box(vec![1u8; 1 << 20]));
        println!("{} MB", all.len());
    }
}

#[allow(unsafe_code)]
fn crash() {
    // SAFETY: there is none. This is the crash we want to see from outside.
    let value = unsafe { std::ptr::without_provenance::<u8>(8).read_volatile() };
    println!("{value}");
}

fn start() -> io::Result<()> {
    // Exercise creation itself. The test binary is already accessible in both
    // cases, and status() inherits the handles instead of opening capture pipes.
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("child");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // no window
    if !command.status()?.success() {
        return Err(io::Error::other("the child started but did not exit successfully"));
    }
    Ok(())
}

/// Asks for whatever is on the clipboard, and does not look at it.
#[cfg(windows)]
#[allow(unsafe_code)]
fn clipboard() -> io::Result<()> {
    use windows_sys::Win32::System::DataExchange::*;
    // SAFETY: plain calls. The handle is not used, and the clipboard is closed again.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let format = EnumClipboardFormats(0);
        let result = if format == 0 {
            Err(io::Error::new(io::ErrorKind::NotFound, "nothing there"))
        } else if GetClipboardData(format).is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        CloseClipboard();
        result
    }
}

/// The process that started this one holds what a game must never see.
#[cfg(windows)]
#[allow(unsafe_code)]
fn parent() -> io::Result<()> {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    let id = std::env::args().nth(3).and_then(|n| n.parse().ok()).unwrap_or(0);
    // SAFETY: only asks for a handle, which is closed at once.
    unsafe {
        let handle = OpenProcess(PROCESS_VM_READ, 0, id);
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(handle);
        Ok(())
    }
}
