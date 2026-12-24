//! What somebody has to know about a computer to understand its speed. Nothing about the person who uses it.

use serde_json::{Value, json};

pub struct Computer {
    pub processor: String,
    pub threads: usize,
    /// Bytes.
    pub memory: u64,
    pub system: String,
    /// Notebooks are slower then.
    pub on_battery: bool,
}

impl Computer {
    pub fn look() -> Computer {
        let threads = std::thread::available_parallelism().map_or(0, |n| n.get());
        Computer { threads, ..system::look() }
    }

    pub fn facts(&self) -> Value {
        json!({
            "processor": self.processor,
            "threads": self.threads,
            "memory_mb": self.memory / 1_000_000,
            "system": self.system,
            "on_battery": self.on_battery,
        })
    }
}

pub use system::has_own_console;

#[cfg(not(windows))]
mod system {
    use super::Computer;

    pub fn look() -> Computer {
        let system = std::env::consts::OS.to_owned();
        Computer { processor: "unknown".to_owned(), threads: 0, memory: 0, system, on_battery: false }
    }
    pub fn has_own_console() -> bool {
        false
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // Calls of the operating system.
mod system {
    use std::ptr::null_mut;

    use windows_sys::Win32::System::Console::GetConsoleProcessList;
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::core::{PCWSTR, w};

    use super::Computer;

    const WINDOWS: PCWSTR = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    const PROCESSOR: PCWSTR = w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");

    /// A text of the registry, from the part that describes the computer. Empty if there is none.
    fn text(key: PCWSTR, name: PCWSTR) -> String {
        let mut text = [0u16; 256];
        let mut bytes = size_of_val(&text) as u32;
        // SAFETY: both names end with zero, and the buffer has room for `bytes` bytes.
        let result = unsafe {
            let into = text.as_mut_ptr().cast();
            RegGetValueW(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_SZ, null_mut(), into, &mut bytes)
        };
        let end = if result == 0 { text.iter().position(|c| *c == 0).unwrap_or(0) } else { 0 };
        String::from_utf16_lossy(&text[..end]).trim().to_owned()
    }

    fn number(key: PCWSTR, name: PCWSTR) -> u32 {
        let (mut number, mut bytes) = (0u32, 4);
        // SAFETY: both names end with zero, and `number` has room for four bytes.
        unsafe {
            let into = (&raw mut number).cast();
            RegGetValueW(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_DWORD, null_mut(), into, &mut bytes);
        }
        number
    }

    fn memory() -> u64 {
        let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: the structure knows its size and can be written.
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 { 0 } else { status.ullTotalPhys }
    }

    pub fn look() -> Computer {
        let build = text(WINDOWS, w!("CurrentBuildNumber"));
        // Windows 11 calls itself 10 in most places.
        let name = if build.parse().unwrap_or(0) >= 22000 { "Windows 11" } else { "Windows" };
        let (version, update) = (text(WINDOWS, w!("DisplayVersion")), number(WINDOWS, w!("UBR")));
        let mut power = SYSTEM_POWER_STATUS::default();
        // SAFETY: the structure can be written.
        let known = unsafe { GetSystemPowerStatus(&mut power) } != 0;
        Computer {
            processor: text(PROCESSOR, w!("ProcessorNameString")),
            threads: 0,
            memory: memory(),
            system: format!("{name} {version} build {build}.{update}"),
            on_battery: known && power.ACLineStatus == 0,
        }
    }

    /// Was a window opened only for this program, as after a double click? It closes together with the program.
    pub fn has_own_console() -> bool {
        let mut others = [0; 2];
        // SAFETY: there is room for two numbers, as we say.
        unsafe { GetConsoleProcessList(others.as_mut_ptr(), 2) == 1 }
    }
}
