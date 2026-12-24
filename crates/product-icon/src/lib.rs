//! Puts the icon and the name of a Rubrix program into the program, so that the task bar and the file manager show them. Windows
//! wants a file of resources for that. It is short, so we write it here and need no other program.

use std::path::PathBuf;

type Outcome<T> = Result<T, Box<dyn std::error::Error>>;

const ICON: u16 = 3;
const ICONS: u16 = 14;
const VERSION: u16 = 16;

fn to_four(bytes: &mut Vec<u8>) {
    bytes.resize(bytes.len().next_multiple_of(4), 0);
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// One resource with a number for its kind and one for its name.
fn resource(all: &mut Vec<u8>, kind: u16, name: u16, content: &[u8]) {
    all.extend((content.len() as u32).to_le_bytes());
    all.extend(32u32.to_le_bytes());
    all.extend([0xFFFF, kind, 0xFFFF, name].into_iter().flat_map(u16::to_le_bytes));
    all.extend(0u32.to_le_bytes());
    // Not to be written to, and in the language that every Windows has.
    all.extend([0x1030u16, 0x0409].into_iter().flat_map(u16::to_le_bytes));
    all.extend([0; 8]);
    all.extend(content);
    to_four(all);
}

/// A part of the description: its name, its value and what is inside of it.
fn part(name: &str, value: &[u8], units: usize, text: bool, inside: &[Vec<u8>]) -> Vec<u8> {
    let mut all = vec![0, 0];
    all.extend((units as u16).to_le_bytes());
    all.extend(u16::from(text).to_le_bytes());
    all.extend(wide(name));
    to_four(&mut all);
    all.extend(value);
    for one in inside {
        to_four(&mut all);
        all.extend(one);
    }
    let length = all.len() as u16;
    all[..2].copy_from_slice(&length.to_le_bytes());
    all
}

fn description(version: &str, title: &str, exe: &str) -> Vec<u8> {
    let mut numbers = version.split(['.', '-']).filter_map(|n| n.parse::<u16>().ok()).chain([0, 0, 0]);
    let mut next = || u32::from(numbers.next().unwrap_or(0));
    let (high, low) = (next() << 16 | next(), next() << 16);
    // The mark of this structure and its version, the version of the file and of the product, and that it is a program.
    let fixed = [0xFEEF_04BD, 0x1_0000, high, low, high, low, 0x3F, 0, 0x4_0004, 1, 0, 0, 0];
    let fixed: Vec<u8> = fixed.into_iter().flat_map(u32::to_le_bytes).collect();
    let line = |name: &str, text: &str| part(name, &wide(text), text.encode_utf16().count() + 1, true, &[]);
    let lines = [
        line("CompanyName", "Rubrix Project"),
        line("FileDescription", title),
        line("FileVersion", version),
        line("LegalCopyright", "Rubrix Project (private test build)"),
        line("OriginalFilename", exe),
        line("ProductName", "Rubrix"),
        line("ProductVersion", version),
    ];
    let texts = part("StringFileInfo", &[], 0, true, &[part("040904b0", &[], 0, true, &lines)]);
    let language: Vec<u8> = [0x0409u16, 0x04B0].into_iter().flat_map(u16::to_le_bytes).collect();
    let languages = part("VarFileInfo", &[], 0, true, &[part("Translation", &language, 4, false, &[])]);
    part("VS_VERSION_INFO", &fixed, fixed.len(), false, &[texts, languages])
}

fn resources(icon: &[u8], version: &str, title: &str, exe: &str) -> Outcome<Vec<u8>> {
    let short =
        |at: usize| -> Outcome<u16> { Ok(u16::from_le_bytes(icon.get(at..at + 2).ok_or("short icon")?.try_into()?)) };
    let long = |at: usize| -> Outcome<usize> {
        Ok(u32::from_le_bytes(icon.get(at..at + 4).ok_or("short icon")?.try_into()?) as usize)
    };
    // Every such file begins with an empty resource.
    let mut all = Vec::new();
    all.extend([0u32, 32, 0xFFFF, 0xFFFF, 0, 0, 0, 0].into_iter().flat_map(u32::to_le_bytes));
    let count = short(4)?;
    let mut list = icon.get(..6).ok_or("short icon")?.to_vec();
    for n in 0..count {
        let entry = 6 + 16 * usize::from(n);
        let (size, start) = (long(entry + 8)?, long(entry + 12)?);
        resource(&mut all, ICON, n + 1, icon.get(start..start + size).ok_or("short icon")?);
        // The same line as in the file, but with a number instead of a place.
        list.extend(&icon[entry..entry + 12]);
        list.extend((n + 1).to_le_bytes());
    }
    resource(&mut all, ICONS, 1, &list);
    resource(&mut all, VERSION, 1, &description(version, title, exe));
    Ok(all)
}

pub fn install(title: &str, exe: &str, icon: &str) -> Outcome<()> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_OS")? != "windows" || std::env::var("CARGO_CFG_TARGET_ENV")? != "msvc" {
        return Ok(());
    }
    let path = PathBuf::from(std::env::var("OUT_DIR")?).join("rubrix.res");
    std::fs::write(&path, resources(&std::fs::read(icon)?, &std::env::var("CARGO_PKG_VERSION")?, title, exe)?)?;
    println!("cargo::rustc-link-arg-bins={}", path.display());
    Ok(())
}
