//! Machine code that was compiled earlier on this computer.
//!
//! An entry is used only if its key is exactly the expected one. The key is readable text with one
//! line for everything the machine code depends on, so a refused entry can say why.

use crate::{Code, Engine, code::WASMTIME};
use game_interface::description::Description;
use std::fmt;

/// Everything machine code depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    /// BLAKE3 of the module.
    pub module: [u8; 32],
    /// Exact version of Wasmtime.
    pub wasmtime: String,
    /// The build of the program, from [`Settings::build`](crate::Settings::build).
    pub engine: String,
    /// Settings of the compiler.
    pub compiler: String,
    /// Features of this processor.
    pub processor: String,
}

impl Key {
    fn lines(&self) -> [(&'static str, String); 5] {
        [
            ("module", blake3::Hash::from(self.module).to_hex().to_string()),
            ("wasmtime", self.wasmtime.clone()),
            ("engine", self.engine.clone()),
            ("compiler", self.compiler.clone()),
            ("processor", self.processor.clone()),
        ]
    }
}
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.lines().iter().try_for_each(|(name, value)| writeln!(f, "{name} {value}"))
    }
}

/// Why an entry of the cache is not used. The remedy is always the same: compile again.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotUsable {
    /// Made for something else. Names the lines of the key that differ.
    Other(Vec<String>),
    /// Not complete, or changed after it was written.
    Damaged,
}
impl fmt::Display for NotUsable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotUsable::Other(lines) => write!(f, "the cached code was made for another {}", lines.join(", ")),
            NotUsable::Damaged => write!(f, "the cached code is damaged"),
        }
    }
}
impl std::error::Error for NotUsable {}

/// First bytes of an entry. Followed by three lengths, a checksum, key, description and code.
const MAGIC: &[u8; 8] = b"gamecode";
const HEAD: usize = 8 + 3 * 8 + 32;

impl Engine {
    /// The key an entry must have to be used by this engine for this module.
    pub fn key(&self, module: [u8; 32]) -> Key {
        let s = &self.0.settings;
        Key {
            module,
            wasmtime: WASMTIME.into(),
            engine: s.build.replace(['\n', '\r'], " "),
            compiler: format!("cranelift, speed, {:?}, stack {}", s.mode, s.limits.stack),
            processor: processor(),
        }
    }

    /// Uses code that [`Code::to_entry`] made earlier, for the module with this hash.
    ///
    /// Only for entries from a folder that belongs to the user and that nothing else fills:
    /// never for anything that came from a network, a package or a hub.
    pub fn load(&self, module: [u8; 32], entry: &[u8]) -> Result<Code, NotUsable> {
        let parts = split(entry).ok_or(NotUsable::Damaged)?;
        let expected = self.key(module);
        if parts.key != expected.to_string() {
            let lines = expected.lines();
            let found: Vec<&str> = parts.key.lines().collect();
            let differs =
                lines.iter().enumerate().filter(|(i, (n, v))| found.get(*i) != Some(&format!("{n} {v}").as_str()));
            return Err(NotUsable::Other(differs.map(|(_, (name, _))| name.to_string()).collect()));
        }
        let description = Description::parse(parts.description).map_err(|_| NotUsable::Damaged)?;
        let compiled = deserialize(&self.0.wasmtime, parts.code).ok_or(NotUsable::Damaged)?;
        Code::new(self.clone(), module, parts.description.to_vec(), description, compiled)
            .map_err(|_| NotUsable::Damaged)
    }
}

/// The only `unsafe` code of the runtime.
#[allow(unsafe_code)]
fn deserialize(engine: &wasmtime::Engine, code: &[u8]) -> Option<wasmtime::Module> {
    // SAFETY: Wasmtime runs these bytes, so they must be exactly what it wrote itself. The caller
    // compared the whole key (same module, Wasmtime version, engine build, settings and processor)
    // and a checksum over the entry, which excludes old and damaged files. Files made on purpose by
    // somebody who can write into the cache folder are excluded by where the folder is: only the
    // user and programs of the user can write there, and they could replace this program as well.
    // Even then the code runs only inside the restricted process of this one game (D-0005, D-0006).
    unsafe { wasmtime::Module::deserialize(engine, code) }.ok()
}

struct Parts<'a> {
    key: &'a str,
    description: &'a [u8],
    code: &'a [u8],
}

fn split(entry: &[u8]) -> Option<Parts<'_>> {
    let (head, body) = entry.split_at_checked(HEAD)?;
    let rest = head.strip_prefix(MAGIC)?;
    let (lengths, sum) = rest.split_at(3 * 8);
    let (n, _) = lengths.as_chunks::<8>();
    let n = [0, 1, 2].map(|i| u64::from_le_bytes(n[i]));
    if n[0].checked_add(n[1])?.checked_add(n[2])? != body.len() as u64 || checksum(lengths, body) != *sum {
        return None;
    }
    let (key, rest) = body.split_at(n[0] as usize);
    let (description, code) = rest.split_at(n[1] as usize);
    Some(Parts { key: std::str::from_utf8(key).ok()?, description, code })
}

fn checksum(lengths: &[u8], body: &[u8]) -> [u8; 32] {
    *blake3::Hasher::new().update(lengths).update(body).finalize().as_bytes()
}

impl Code {
    /// Bytes for the cache on this computer. [`Engine::load`] turns them into code again.
    pub fn to_entry(&self) -> Result<Vec<u8>, crate::GameError> {
        let inner = &self.0;
        let key = inner.engine.key(inner.hash).to_string();
        let code = inner
            .module
            .serialize()
            .map_err(|e| crate::GameError::refused(format!("the compiled code cannot be stored: {e:#}")))?;
        let lengths: Vec<u8> =
            [key.len(), inner.section.len(), code.len()].iter().flat_map(|n| (*n as u64).to_le_bytes()).collect();
        let body = [key.as_bytes(), &inner.section, &code].concat();
        Ok([MAGIC, lengths.as_slice(), &checksum(&lengths, &body), &body].concat())
    }
}

/// What the compiler asks the processor for, so that code from a stronger one is never used here,
/// and code from a weaker one is replaced.
fn processor() -> String {
    #[cfg(target_arch = "x86_64")]
    {
        macro_rules! features {
            ($($name:tt)*) => { [$(($name, std::arch::is_x86_feature_detected!($name))),*] };
        }
        let all = features!("sse3" "ssse3" "sse4.1" "sse4.2" "popcnt" "avx" "avx2" "fma" "bmi1" "bmi2" "lzcnt" "avx512f" "avx512dq" "avx512vl" "avx512bitalg" "avx512vbmi");
        let found: Vec<&str> = all.iter().filter(|f| f.1).map(|f| f.0).collect();
        format!("x86_64 {}", found.join(" "))
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        std::env::consts::ARCH.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_in_the_key_is_the_one_that_is_built() {
        let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock")).unwrap();
        let entry = format!("name = \"wasmtime\"\nversion = \"{WASMTIME}\"");
        assert!(lock.replace('\r', "").contains(&entry), "change WASMTIME in code.rs to the version in Cargo.lock");
    }
}
